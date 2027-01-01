use std::ffi::{c_char, c_void, CStr, CString};
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, AtomicUsize, Ordering};
use std::sync::Mutex;

use yukines_libretro::sys::*;
use yukines_libretro::*;
use yukines_tests::synthetic_rom::{build, Spec};

#[path = "libretro_smoke/rollback.rs"]
mod rollback;

const OPTION_COUNT: usize = 49;
static TEST_LOCK: Mutex<()> = Mutex::new(());

struct TestSessionGuard<'a> {
    _lock: std::sync::MutexGuard<'a, ()>,
}

impl<'a> TestSessionGuard<'a> {
    fn acquire() -> Self {
        let lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        retro_deinit();
        Self { _lock: lock }
    }
}

impl Drop for TestSessionGuard<'_> {
    fn drop(&mut self) {
        retro_deinit();
    }
}

static CALLBACK_ERRORS: AtomicUsize = AtomicUsize::new(0);
static PIXEL_FORMAT_SEEN: AtomicU32 = AtomicU32::new(u32::MAX);
static VIDEO_CALLS: AtomicUsize = AtomicUsize::new(0);
static AUDIO_FRAMES: AtomicUsize = AtomicUsize::new(0);
static LAST_WIDTH: AtomicUsize = AtomicUsize::new(0);
static LAST_HEIGHT: AtomicUsize = AtomicUsize::new(0);
static LAST_PITCH: AtomicUsize = AtomicUsize::new(0);
static CONTROLLER_PORTS: AtomicUsize = AtomicUsize::new(0);
static SAVED_PORT0_TYPES: AtomicPtr<retro_controller_description> =
    AtomicPtr::new(std::ptr::null_mut());
static SAVED_PORT0_COUNT: AtomicUsize = AtomicUsize::new(0);
static INPUT_DESCRIPTOR_COUNT: AtomicUsize = AtomicUsize::new(0);
static OPTIONS_V2_CATEGORIES: AtomicUsize = AtomicUsize::new(0);
static OPTIONS_V2_DEFINITIONS: AtomicUsize = AtomicUsize::new(0);
static ACHIEVEMENTS_SEEN: AtomicBool = AtomicBool::new(false);
static DISK_EXT_SEEN: AtomicBool = AtomicBool::new(false);

static V2_NOCAT_V2_CALLS: AtomicUsize = AtomicUsize::new(0);
static V2_NOCAT_V1_CALLS: AtomicUsize = AtomicUsize::new(0);
static FALLBACK_V1_COUNT: AtomicUsize = AtomicUsize::new(0);
static FALLBACK_LEGACY_COUNT: AtomicUsize = AtomicUsize::new(0);

fn record_error(ok: bool) {
    if !ok {
        CALLBACK_ERRORS.fetch_add(1, Ordering::Relaxed);
    }
}

unsafe extern "C" fn environment(command: u32, data: *mut c_void) -> bool {
    match command {
        RETRO_ENVIRONMENT_SET_PIXEL_FORMAT => {
            if data.is_null() {
                record_error(false);
                return false;
            }
            let fmt = unsafe { *data.cast::<u32>() };
            PIXEL_FORMAT_SEEN.store(fmt, Ordering::Relaxed);
            fmt == 1
        }
        RETRO_ENVIRONMENT_GET_SYSTEM_DIRECTORY => {
            if !data.is_null() {
                unsafe { *data.cast::<*const c_char>() = std::ptr::null() };
            }
            true
        }
        RETRO_ENVIRONMENT_GET_CORE_OPTIONS_VERSION => {
            if !data.is_null() {
                unsafe { *data.cast::<u32>() = 2 };
            }
            true
        }
        RETRO_ENVIRONMENT_GET_LANGUAGE => false,
        RETRO_ENVIRONMENT_SET_CORE_OPTIONS_V2 => {
            if data.is_null() {
                record_error(false);
                return false;
            }
            let options = unsafe { &*data.cast::<retro_core_options_v2>() };
            if options.categories.is_null() || options.definitions.is_null() {
                record_error(false);
                return false;
            }
            let mut cat_count = 0usize;
            while cat_count <= 8 {
                let entry = unsafe { &*options.categories.add(cat_count) };
                if entry.key.is_null() {
                    break;
                }
                record_error(!entry.desc.is_null());
                record_error(!entry.info.is_null());
                cat_count += 1;
            }
            let mut def_count = 0usize;
            while def_count <= 64 {
                let entry = unsafe { &*options.definitions.add(def_count) };
                if entry.key.is_null() {
                    break;
                }
                record_error(!entry.desc.is_null());
                record_error(!entry.desc_categorized.is_null());
                record_error(!entry.info.is_null());
                record_error(!entry.info_categorized.is_null());
                let key = unsafe { CStr::from_ptr(entry.key) }.to_bytes();
                if entry.default_value.is_null() {
                    record_error(false);
                } else if key.starts_with(b"yukines_overscan_") {
                    record_error(unsafe { CStr::from_ptr(entry.default_value) } == c"0");
                }
                record_error(entry.values.iter().any(|v| v.value.is_null()));
                for val in &entry.values {
                    if val.value.is_null() {
                        break;
                    }
                    record_error(!val.label.is_null());
                }
                def_count += 1;
            }
            OPTIONS_V2_CATEGORIES.store(cat_count, Ordering::Relaxed);
            OPTIONS_V2_DEFINITIONS.store(def_count, Ordering::Relaxed);
            true
        }
        RETRO_ENVIRONMENT_SET_CONTROLLER_INFO => {
            if data.is_null() {
                record_error(false);
                return false;
            }
            let ptr = data.cast::<retro_controller_info>();
            let mut count = 0usize;
            while count <= 4 {
                let entry = unsafe { &*ptr.add(count) };
                if entry.types.is_null() {
                    record_error(entry.num_types == 0);
                    break;
                }
                if count == 0 {
                    // Simulate RetroArch shallow-copying the inner `types` pointer
                    // to verify static lifetime after retro_set_environment returns.
                    SAVED_PORT0_TYPES.store(entry.types.cast_mut(), Ordering::Relaxed);
                    SAVED_PORT0_COUNT.store(entry.num_types as usize, Ordering::Relaxed);
                }
                record_error(entry.num_types > 0);
                count += 1;
            }
            CONTROLLER_PORTS.store(count, Ordering::Relaxed);
            true
        }
        RETRO_ENVIRONMENT_SET_INPUT_DESCRIPTORS => {
            if data.is_null() {
                record_error(false);
                return false;
            }
            let ptr = data.cast::<retro_input_descriptor>();
            let mut count = 0usize;
            while count <= 64 {
                let entry = unsafe { &*ptr.add(count) };
                if entry.description.is_null() {
                    break;
                }
                count += 1;
            }
            INPUT_DESCRIPTOR_COUNT.store(count, Ordering::Relaxed);
            true
        }
        RETRO_ENVIRONMENT_SET_SUPPORT_ACHIEVEMENTS => {
            let ok = !data.is_null() && unsafe { *data.cast::<bool>() };
            record_error(ok);
            ACHIEVEMENTS_SEEN.store(ok, Ordering::Relaxed);
            true
        }
        RETRO_ENVIRONMENT_SET_DISK_CONTROL_EXT_INTERFACE => {
            if data.is_null() {
                DISK_EXT_SEEN.store(false, Ordering::Relaxed);
                return true;
            }
            let iface = unsafe { &*data.cast::<retro_disk_control_ext_callback>() };
            let ok = iface.get_image_index.is_some() && iface.set_image_index.is_some();
            record_error(ok);
            DISK_EXT_SEEN.store(ok, Ordering::Relaxed);
            true
        }
        RETRO_ENVIRONMENT_GET_VARIABLE => false,
        RETRO_ENVIRONMENT_GET_VARIABLE_UPDATE => {
            if !data.is_null() {
                unsafe { *data.cast::<bool>() = false };
            }
            true
        }
        _ => true,
    }
}

unsafe extern "C" fn env_v2_no_categories(command: u32, data: *mut c_void) -> bool {
    match command {
        RETRO_ENVIRONMENT_GET_CORE_OPTIONS_VERSION => {
            if !data.is_null() {
                unsafe { *data.cast::<u32>() = 2 };
            }
            true
        }
        RETRO_ENVIRONMENT_GET_LANGUAGE => false,
        RETRO_ENVIRONMENT_SET_CORE_OPTIONS_V2 => {
            V2_NOCAT_V2_CALLS.fetch_add(1, Ordering::Relaxed);
            // Returning false here means categories are disabled, NOT that V2 failed.
            false
        }
        RETRO_ENVIRONMENT_SET_CORE_OPTIONS => {
            V2_NOCAT_V1_CALLS.fetch_add(1, Ordering::Relaxed);
            true
        }
        _ => true,
    }
}

unsafe extern "C" fn env_v1_only(command: u32, data: *mut c_void) -> bool {
    match command {
        RETRO_ENVIRONMENT_GET_CORE_OPTIONS_VERSION => {
            if !data.is_null() {
                unsafe { *data.cast::<u32>() = 1 };
            }
            true
        }
        RETRO_ENVIRONMENT_GET_LANGUAGE => false,
        RETRO_ENVIRONMENT_SET_CORE_OPTIONS_V2 => {
            record_error(false);
            false
        }
        RETRO_ENVIRONMENT_SET_CORE_OPTIONS => {
            if data.is_null() {
                record_error(false);
                return false;
            }
            let ptr = data.cast::<retro_core_option_definition>();
            let mut count = 0usize;
            while count <= 64 {
                let entry = unsafe { &*ptr.add(count) };
                if entry.key.is_null() {
                    break;
                }
                record_error(!entry.desc.is_null());
                record_error(!entry.info.is_null());
                count += 1;
            }
            FALLBACK_V1_COUNT.store(count, Ordering::Relaxed);
            true
        }
        _ => true,
    }
}

unsafe extern "C" fn env_legacy_only(command: u32, data: *mut c_void) -> bool {
    match command {
        RETRO_ENVIRONMENT_GET_CORE_OPTIONS_VERSION => false,
        RETRO_ENVIRONMENT_SET_CORE_OPTIONS_V2 | RETRO_ENVIRONMENT_SET_CORE_OPTIONS => {
            record_error(false);
            false
        }
        RETRO_ENVIRONMENT_SET_VARIABLES => {
            if data.is_null() {
                record_error(false);
                return false;
            }
            let ptr = data.cast::<retro_variable>();
            let mut count = 0usize;
            while count <= 64 {
                let entry = unsafe { &*ptr.add(count) };
                if entry.key.is_null() {
                    record_error(entry.value.is_null());
                    break;
                }
                record_error(!entry.value.is_null());
                count += 1;
            }
            FALLBACK_LEGACY_COUNT.store(count, Ordering::Relaxed);
            true
        }
        _ => true,
    }
}

unsafe extern "C" fn video(data: *const c_void, width: u32, height: u32, pitch: usize) {
    record_error(!data.is_null());
    VIDEO_CALLS.fetch_add(1, Ordering::Relaxed);
    LAST_WIDTH.store(width as usize, Ordering::Relaxed);
    LAST_HEIGHT.store(height as usize, Ordering::Relaxed);
    LAST_PITCH.store(pitch, Ordering::Relaxed);
}

unsafe extern "C" fn audio_batch(data: *const i16, frames: usize) -> usize {
    record_error(!data.is_null() || frames == 0);
    AUDIO_FRAMES.fetch_add(frames, Ordering::Relaxed);
    frames
}

unsafe extern "C" fn input_poll() {}

unsafe extern "C" fn input_state(_port: u32, _device: u32, _index: u32, _id: u32) -> i16 {
    0
}

#[test]
fn libretro_abi_constants_and_struct_layouts_match_official_header() {
    assert_eq!(1, RETRO_PIXEL_FORMAT_XRGB8888);
    assert_eq!(6, RETRO_ENVIRONMENT_SET_MESSAGE);
    assert_eq!(16, RETRO_ENVIRONMENT_SET_VARIABLES);
    assert_eq!(27, RETRO_ENVIRONMENT_GET_LOG_INTERFACE);
    assert_eq!(39, RETRO_ENVIRONMENT_GET_LANGUAGE);
    assert_eq!(47 | 0x10000, RETRO_ENVIRONMENT_GET_AUDIO_VIDEO_ENABLE);
    assert_eq!(52, RETRO_ENVIRONMENT_GET_CORE_OPTIONS_VERSION);
    assert_eq!(53, RETRO_ENVIRONMENT_SET_CORE_OPTIONS);
    assert_eq!(54, RETRO_ENVIRONMENT_SET_CORE_OPTIONS_INTL);
    assert_eq!(55, RETRO_ENVIRONMENT_SET_CORE_OPTIONS_DISPLAY);
    assert_eq!(59, RETRO_ENVIRONMENT_GET_MESSAGE_INTERFACE_VERSION);
    assert_eq!(60, RETRO_ENVIRONMENT_SET_MESSAGE_EXT);
    assert_eq!(67, RETRO_ENVIRONMENT_SET_CORE_OPTIONS_V2);
    assert_eq!(68, RETRO_ENVIRONMENT_SET_CORE_OPTIONS_V2_INTL);
    assert_eq!(
        69,
        RETRO_ENVIRONMENT_SET_CORE_OPTIONS_UPDATE_DISPLAY_CALLBACK
    );
    assert_eq!(42 | 0x10000, RETRO_ENVIRONMENT_SET_SUPPORT_ACHIEVEMENTS);
    assert_eq!(36 | 0x10000, RETRO_ENVIRONMENT_SET_MEMORY_MAPS);
    assert_eq!(4, RETRO_MEMDESC_SYSTEM_RAM);
    assert_eq!(8, RETRO_MEMDESC_SAVE_RAM);
    assert_eq!(1, RETRO_LANGUAGE_JAPANESE);
    assert_eq!(12, RETRO_LANGUAGE_CHINESE_SIMPLIFIED);

    assert_eq!(13, RETRO_DEVICE_ID_JOYPAD_R2);
    assert_eq!(0x101, RETRO_DEVICE_SNES_JOYPAD);
    assert_eq!(2, RETRO_DEVICE_ID_LIGHTGUN_TRIGGER);
    assert_eq!(13, RETRO_DEVICE_ID_LIGHTGUN_SCREEN_X);
    assert_eq!(14, RETRO_DEVICE_ID_LIGHTGUN_SCREEN_Y);
    assert_eq!(15, RETRO_DEVICE_ID_LIGHTGUN_IS_OFFSCREEN);
    assert_eq!(16, RETRO_DEVICE_ID_LIGHTGUN_RELOAD);

    assert_eq!(
        std::mem::size_of::<*const c_void>(),
        std::mem::size_of::<retro_log_callback>()
    );
    assert_eq!(
        std::mem::size_of::<*const c_char>() * 2,
        std::mem::size_of::<retro_message>()
    );
    assert!(std::mem::size_of::<retro_message_ext>() >= std::mem::size_of::<*const c_char>() + 21);

    assert_eq!(128, RETRO_NUM_CORE_OPTION_VALUES_MAX);
    assert_eq!(
        2 * std::mem::size_of::<*mut c_void>(),
        std::mem::size_of::<retro_core_options_v2>()
    );
    assert_eq!(
        2 * std::mem::size_of::<*mut c_void>(),
        std::mem::size_of::<retro_core_options_v2_intl>()
    );
    assert_eq!(
        2 * std::mem::size_of::<*mut c_void>(),
        std::mem::size_of::<retro_core_options_intl>()
    );
    assert_eq!(
        std::mem::size_of::<retro_core_options_update_display_callback_t>(),
        std::mem::size_of::<retro_core_options_update_display_callback>()
    );
    assert!(
        std::mem::offset_of!(retro_disk_control_ext_callback, get_image_index)
            < std::mem::offset_of!(retro_disk_control_ext_callback, set_image_index)
    );
    let _av_fn: unsafe extern "C" fn(*mut retro_system_av_info) = retro_get_system_av_info;
}

#[test]
fn mock_frontend_drives_complete_lifecycle() {
    let _guard = TestSessionGuard::acquire();
    CALLBACK_ERRORS.store(0, Ordering::Relaxed);
    PIXEL_FORMAT_SEEN.store(u32::MAX, Ordering::Relaxed);
    VIDEO_CALLS.store(0, Ordering::Relaxed);
    AUDIO_FRAMES.store(0, Ordering::Relaxed);
    CONTROLLER_PORTS.store(0, Ordering::Relaxed);
    SAVED_PORT0_TYPES.store(std::ptr::null_mut(), Ordering::Relaxed);
    SAVED_PORT0_COUNT.store(0, Ordering::Relaxed);
    INPUT_DESCRIPTOR_COUNT.store(0, Ordering::Relaxed);
    OPTIONS_V2_CATEGORIES.store(0, Ordering::Relaxed);
    OPTIONS_V2_DEFINITIONS.store(0, Ordering::Relaxed);
    ACHIEVEMENTS_SEEN.store(false, Ordering::Relaxed);
    DISK_EXT_SEEN.store(false, Ordering::Relaxed);

    retro_set_environment(Some(environment));
    retro_set_video_refresh(Some(video));
    retro_set_audio_sample_batch(Some(audio_batch));
    retro_set_input_poll(Some(input_poll));
    retro_set_input_state(Some(input_state));
    retro_init();
    assert_eq!(1, retro_api_version());
    let mut sys_info = retro_system_info {
        library_name: std::ptr::null(),
        library_version: std::ptr::null(),
        valid_extensions: std::ptr::null(),
        need_fullpath: false,
        block_extract: false,
    };
    retro_get_system_info(&mut sys_info);
    assert!(!sys_info.library_name.is_null());
    assert_eq!(
        "YukiNES",
        unsafe { CStr::from_ptr(sys_info.library_name) }
            .to_str()
            .unwrap()
    );
    assert_eq!(4, CONTROLLER_PORTS.load(Ordering::Relaxed));
    assert_eq!(5, OPTIONS_V2_CATEGORIES.load(Ordering::Relaxed));
    assert_eq!(OPTION_COUNT, OPTIONS_V2_DEFINITIONS.load(Ordering::Relaxed));
    assert!(ACHIEVEMENTS_SEEN.load(Ordering::Relaxed));
    assert!(DISK_EXT_SEEN.load(Ordering::Relaxed));

    // Read controller descriptions *after* retro_set_environment has returned.
    let port0_ptr = SAVED_PORT0_TYPES.load(Ordering::Relaxed);
    assert!(!port0_ptr.is_null());
    assert_eq!(5, SAVED_PORT0_COUNT.load(Ordering::Relaxed));
    let first_desc = unsafe { CStr::from_ptr((*port0_ptr).desc) }
        .to_str()
        .unwrap();
    assert_eq!("Auto", first_desc);

    let mut rom = build(Spec {
        prg_banks16k: 2,
        battery: true,
        nes2: false,
        ..Default::default()
    });
    // Loop at $8000:
    // LDA $8100 -> STA $0020 (tests ROM cheat at $8100)
    // LDA $8101 -> STA $0021 (tests compare-byte ROM cheat at $8101)
    // LDA $0010 -> STA $0022 (tests mirrored RAM cheat at $0810 -> $0010)
    // JMP $8000
    let code: &[u8] = &[
        0xAD, 0x00, 0x81, 0x85, 0x20, 0xAD, 0x01, 0x81, 0x85, 0x21, 0xA5, 0x10, 0x85, 0x22, 0x4C,
        0x00, 0x80,
    ];
    rom[16..16 + code.len()].copy_from_slice(code);
    rom[16 + 0x0100] = 0x11;
    rom[16 + 0x0101] = 0x22;
    let reset = 16 + 32768 - 4;
    rom[reset] = 0x00;
    rom[reset + 1] = 0x80;

    let path = CString::new("battery.nes").unwrap();
    let info = retro_game_info {
        path: path.as_ptr(),
        data: rom.as_ptr().cast::<c_void>(),
        size: rom.len(),
        meta: std::ptr::null(),
    };
    assert!(retro_load_game(&info));
    assert!(!DISK_EXT_SEEN.load(Ordering::Relaxed));
    assert_eq!(1, PIXEL_FORMAT_SEEN.load(Ordering::Relaxed));
    assert_eq!(42, INPUT_DESCRIPTOR_COUNT.load(Ordering::Relaxed));

    let mut av = retro_system_av_info::default();
    retro_get_system_av_info(&mut av);
    assert_eq!(256, av.geometry.base_width);
    assert_eq!(240, av.geometry.base_height);
    assert!(av.timing.fps > 60.0);
    assert_eq!(48_000.0, av.timing.sample_rate);

    for _ in 0..10 {
        retro_run();
    }
    assert_eq!(10, VIDEO_CALLS.load(Ordering::Relaxed));
    assert!(AUDIO_FRAMES.load(Ordering::Relaxed) > 0);
    assert_eq!(256, LAST_WIDTH.load(Ordering::Relaxed));
    assert_eq!(240, LAST_HEIGHT.load(Ordering::Relaxed));
    assert_eq!(1024, LAST_PITCH.load(Ordering::Relaxed));

    let serialize_size = retro_serialize_size();
    assert!(serialize_size > 0);
    let mut small = vec![0u8; serialize_size - 1];
    assert!(
        !retro_serialize(small.as_mut_ptr().cast::<c_void>(), small.len()),
        "retro_serialize must reject buffers smaller than retro_serialize_size()"
    );
    let mut state = vec![0u8; serialize_size];
    assert!(retro_serialize(
        state.as_mut_ptr().cast::<c_void>(),
        state.len()
    ));
    retro_run();
    assert!(retro_unserialize(
        state.as_ptr().cast::<c_void>(),
        state.len()
    ));

    assert_eq!(0x800, retro_get_memory_size(RETRO_MEMORY_SYSTEM_RAM));
    let ram = retro_get_memory_data(RETRO_MEMORY_SYSTEM_RAM).cast::<u8>();
    assert!(!ram.is_null());
    assert_eq!(0x2000, retro_get_memory_size(RETRO_MEMORY_SAVE_RAM));
    assert!(!retro_get_memory_data(RETRO_MEMORY_SAVE_RAM).is_null());

    // Baseline values before cheats
    unsafe {
        assert_eq!(0x11, *ram.add(0x20));
        assert_eq!(0x22, *ram.add(0x21));
        assert_eq!(0x00, *ram.add(0x22));
    }

    // Sparse indices, multi-code '+', mirrored RAM ($0810 -> $0010), compare match & mismatch
    retro_cheat_reset();
    let slot5 = CString::new("8100:AA + 0810:5A").unwrap();
    let slot9_mismatch = CString::new("8101:BB:99").unwrap();
    retro_cheat_set(5, true, slot5.as_ptr());
    retro_cheat_set(9, true, slot9_mismatch.as_ptr());
    retro_run();
    unsafe {
        assert_eq!(0xAA, *ram.add(0x20));
        assert_eq!(0x22, *ram.add(0x21), "mismatched compare byte must not patch");
        assert_eq!(0x5A, *ram.add(0x22), "mirrored RAM address $0810 must patch $0010");
    }

    // Update slot 9 with matching compare byte without disturbing slot 5
    let slot9_match = CString::new("8101:BB:22").unwrap();
    retro_cheat_set(9, true, slot9_match.as_ptr());
    retro_run();
    unsafe {
        assert_eq!(0xAA, *ram.add(0x20));
        assert_eq!(0xBB, *ram.add(0x21));
        assert_eq!(0x5A, *ram.add(0x22));
    }

    // Disable slot 5 while keeping slot 9 active
    retro_cheat_set(5, false, slot5.as_ptr());
    retro_run();
    unsafe {
        assert_eq!(0x11, *ram.add(0x20));
        assert_eq!(0xBB, *ram.add(0x21));
        assert_eq!(0x00, *ram.add(0x22));
    }

    // Invalid UTF-8 at slot 9 must clear slot 9 rather than leaving it enabled
    let bad_utf8: [u8; 3] = [0xFF, 0xFE, 0x00];
    retro_cheat_set(9, false, bad_utf8.as_ptr().cast::<c_char>());
    retro_run();
    unsafe {
        assert_eq!(0x22, *ram.add(0x21));
    }

    // Malformed 8-char Game Genie targeting $8100 with trailing garbage must be rejected
    let valid_gg_8100 = yukines_core::rom::GameGenie::encode(&yukines_core::rom::Cheat {
        enabled: true,
        description: String::new(),
        address: 0x8100,
        value: 0xDD,
        has_compare: false,
        compare: 0,
    });
    let bad_gg = CString::new(format!("{valid_gg_8100}??")).unwrap();
    retro_cheat_set(2, true, bad_gg.as_ptr());
    retro_run();
    unsafe {
        assert_eq!(0x11, *ram.add(0x20), "malformed 8-char GG must be rejected");
    }

    // Valid Pro Action Rocky encoding for $8100 -> $CC (compare $11)
    let par = yukines_core::rom::ProActionRocky::encode(&yukines_core::rom::Cheat {
        enabled: true,
        description: String::new(),
        address: 0x8100,
        value: 0xCC,
        has_compare: true,
        compare: 0x11,
    });
    let par_c = CString::new(par).unwrap();
    retro_cheat_set(3, true, par_c.as_ptr());
    retro_run();
    unsafe {
        assert_eq!(0xCC, *ram.add(0x20));
    }

    // Non-ASCII 8-byte UTF-8 input must not panic in Rocky decoder and must clear slot 3
    let non_ascii_8bytes = CString::new("é123456").unwrap();
    retro_cheat_set(3, false, non_ascii_8bytes.as_ptr());
    retro_run();
    unsafe {
        assert_eq!(0x11, *ram.add(0x20));
    }

    // Re-enable slot 3, then delete via NULL code and confirm original ROM byte returns
    retro_cheat_set(3, true, par_c.as_ptr());
    retro_run();
    unsafe {
        assert_eq!(0xCC, *ram.add(0x20));
    }
    retro_cheat_set(3, true, std::ptr::null());
    retro_run();
    unsafe {
        assert_eq!(0x11, *ram.add(0x20));
    }

    retro_unload_game();
    assert!(DISK_EXT_SEEN.load(Ordering::Relaxed));
    assert_eq!(0, retro_serialize_size());
    assert_eq!(0, retro_get_memory_size(RETRO_MEMORY_SYSTEM_RAM));
    assert_eq!(0, CALLBACK_ERRORS.load(Ordering::Relaxed));
}

#[test]
fn core_options_version_negotiation_matches_libretro_spec() {
    let _guard = TestSessionGuard::acquire();
    CALLBACK_ERRORS.store(0, Ordering::Relaxed);
    V2_NOCAT_V2_CALLS.store(0, Ordering::Relaxed);
    V2_NOCAT_V1_CALLS.store(0, Ordering::Relaxed);
    FALLBACK_V1_COUNT.store(0, Ordering::Relaxed);
    FALLBACK_LEGACY_COUNT.store(0, Ordering::Relaxed);

    // Version 2 with categories disabled (returns false): must NOT re-register via V1.
    retro_set_environment(Some(env_v2_no_categories));
    assert_eq!(1, V2_NOCAT_V2_CALLS.load(Ordering::Relaxed));
    assert_eq!(0, V2_NOCAT_V1_CALLS.load(Ordering::Relaxed));

    // Version 1 frontend: registers via SET_CORE_OPTIONS only.
    retro_set_environment(Some(env_v1_only));
    assert_eq!(OPTION_COUNT, FALLBACK_V1_COUNT.load(Ordering::Relaxed));

    // Version 0 / unsupported version query: registers via SET_VARIABLES only.
    retro_set_environment(Some(env_legacy_only));
    assert_eq!(OPTION_COUNT, FALLBACK_LEGACY_COUNT.load(Ordering::Relaxed));
    assert_eq!(0, CALLBACK_ERRORS.load(Ordering::Relaxed));
}

static CUSTOM_SYS_DIR_PTR: AtomicPtr<c_char> = AtomicPtr::new(std::ptr::null_mut());
static LAST_FIRST_PIXEL: AtomicU32 = AtomicU32::new(0);

unsafe extern "C" fn env_yukines_options(command: u32, data: *mut c_void) -> bool {
    match command {
        RETRO_ENVIRONMENT_SET_PIXEL_FORMAT => {
            !data.is_null() && unsafe { *data.cast::<u32>() } == RETRO_PIXEL_FORMAT_XRGB8888
        }
        RETRO_ENVIRONMENT_GET_SYSTEM_DIRECTORY => {
            if !data.is_null() {
                unsafe { *data.cast::<*const c_char>() = CUSTOM_SYS_DIR_PTR.load(Ordering::Relaxed) };
            }
            true
        }
        RETRO_ENVIRONMENT_GET_VARIABLE => {
            if data.is_null() {
                return false;
            }
            let var = unsafe { &mut *data.cast::<retro_variable>() };
            if var.key.is_null() {
                return false;
            }
            let key = unsafe { CStr::from_ptr(var.key) }.to_bytes();
            match key {
                b"yukines_overscan_v" => {
                    var.value = c"4".as_ptr();
                    true
                }
                b"yukines_palette" => {
                    var.value = c"custom".as_ptr();
                    true
                }
                _ => false,
            }
        }
        RETRO_ENVIRONMENT_GET_VARIABLE_UPDATE => {
            if !data.is_null() {
                unsafe { *data.cast::<bool>() = false };
            }
            true
        }
        _ => true,
    }
}

unsafe extern "C" fn video_capture_pixel(
    data: *const c_void,
    width: u32,
    height: u32,
    pitch: usize,
) {
    LAST_WIDTH.store(width as usize, Ordering::Relaxed);
    LAST_HEIGHT.store(height as usize, Ordering::Relaxed);
    LAST_PITCH.store(pitch, Ordering::Relaxed);
    if !data.is_null() {
        LAST_FIRST_PIXEL.store(unsafe { *data.cast::<u32>() }, Ordering::Relaxed);
    }
}

#[test]
fn yukines_options_and_custom_palette_take_effect() {
    let _guard = TestSessionGuard::acquire();
    let dir = std::env::temp_dir().join(format!("yukines_libretro_pal_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // 64 entries * 3 RGB bytes = 192 bytes, all filled with distinctive (0x12, 0x34, 0x56).
    let mut pal = Vec::with_capacity(192);
    for _ in 0..64 {
        pal.extend_from_slice(&[0x12, 0x34, 0x56]);
    }
    std::fs::write(dir.join("yukines.pal"), &pal).unwrap();
    let sys_dir_c = CString::new(dir.to_string_lossy().as_ref()).unwrap();
    CUSTOM_SYS_DIR_PTR.store(sys_dir_c.as_ptr().cast_mut(), Ordering::Relaxed);

    retro_set_environment(Some(env_yukines_options));
    retro_set_video_refresh(Some(video_capture_pixel));
    retro_set_audio_sample_batch(Some(audio_batch));
    retro_set_input_poll(Some(input_poll));
    retro_set_input_state(Some(input_state));
    retro_init();

    let mut rom = build(Spec {
        prg_banks16k: 2,
        ..Default::default()
    });
    let code: &[u8] = &[0x4C, 0x00, 0x80];
    rom[16..16 + code.len()].copy_from_slice(code);
    let reset = 16 + 32768 - 4;
    rom[reset] = 0x00;
    rom[reset + 1] = 0x80;

    let path = CString::new("paltest.nes").unwrap();
    let info = retro_game_info {
        path: path.as_ptr(),
        data: rom.as_ptr().cast::<c_void>(),
        size: rom.len(),
        meta: std::ptr::null(),
    };
    assert!(retro_load_game(&info));
    retro_run();
    retro_run();

    // The legacy vertical option crops both edges by 4 px.
    assert_eq!(256, LAST_WIDTH.load(Ordering::Relaxed));
    assert_eq!(232, LAST_HEIGHT.load(Ordering::Relaxed));
    // Custom yukines.pal color (0x12, 0x34, 0x56) -> XRGB8888 0x00123456.
    assert_eq!(0x0012_3456, LAST_FIRST_PIXEL.load(Ordering::Relaxed) & 0x00FF_FFFF);

    retro_unload_game();
    CUSTOM_SYS_DIR_PTR.store(std::ptr::null_mut(), Ordering::Relaxed);
    let _ = std::fs::remove_dir_all(&dir);
}

static VT_GEOMETRY: Mutex<Vec<retro_game_geometry>> = Mutex::new(Vec::new());
static VT_VIDEO_PIXELS: Mutex<Vec<u32>> = Mutex::new(Vec::new());

unsafe extern "C" fn vt_environment(command: u32, data: *mut c_void) -> bool {
    match command {
        RETRO_ENVIRONMENT_SET_GEOMETRY => {
            VT_GEOMETRY
                .lock()
                .unwrap()
                .push(unsafe { *data.cast::<retro_game_geometry>() });
            true
        }
        RETRO_ENVIRONMENT_GET_VARIABLE => {
            let variable = unsafe { &mut *data.cast::<retro_variable>() };
            if matches!(
                unsafe { CStr::from_ptr(variable.key) }.to_bytes(),
                b"yukines_overscan_h" | b"yukines_overscan_v"
            ) {
                variable.value = c"8".as_ptr();
                true
            } else {
                false
            }
        }
        _ => unsafe { environment(command, data) },
    }
}

unsafe extern "C" fn vt_video(data: *const c_void, width: u32, height: u32, pitch: usize) {
    if LAST_WIDTH.load(Ordering::Relaxed) != width as usize {
        record_error(VT_GEOMETRY.lock().unwrap().last().is_some_and(|geometry| {
            (geometry.base_width, geometry.base_height) == (width, height)
        }));
    }
    unsafe { video(data, width, height, pitch) };
    if data.is_null() || pitch < width as usize * 4 {
        record_error(false);
        return;
    }
    let mut pixels = VT_VIDEO_PIXELS.lock().unwrap();
    pixels.clear();
    for row in 0..height as usize {
        let start = unsafe { data.cast::<u8>().add(row * pitch).cast::<u32>() };
        pixels.extend_from_slice(unsafe { std::slice::from_raw_parts(start, width as usize) });
    }
}

#[test]
fn libretro_notifies_geometry_before_native_frames_and_exports_full_vt_ram() {
    let _guard = TestSessionGuard::acquire();
    VT_GEOMETRY.lock().unwrap().clear();
    VT_VIDEO_PIXELS.lock().unwrap().clear();
    CALLBACK_ERRORS.store(0, Ordering::Relaxed);
    LAST_WIDTH.store(240, Ordering::Relaxed);
    retro_set_environment(Some(vt_environment));
    retro_set_video_refresh(Some(vt_video));
    retro_init();

    let load = |rom: &[u8]| {
        let info = retro_game_info {
            path: c"vt-native.nes".as_ptr(),
            data: rom.as_ptr().cast(),
            size: rom.len(),
            meta: std::ptr::null(),
        };
        assert!(retro_load_game(&info));
    };
    for (console, mapper) in [(8, 256), (9, 296)] {
        load(&yukines_tests::vt_test_rom(
            console,
            mapper,
            0,
            &[0x4C, 0, 0xE0],
        ));
        assert_eq!(retro_get_memory_size(RETRO_MEMORY_SYSTEM_RAM), 4096);
        let ram = retro_get_memory_data(RETRO_MEMORY_SYSTEM_RAM).cast::<u8>();
        assert!(!ram.is_null());
        unsafe { ram.add(0xFFF).write(0x37) };
        retro_run();
        assert_eq!(unsafe { ram.add(0xFFF).read() }, 0x37);
        retro_unload_game();
    }

    let rom = yukines_tests::vt369_frame_rom(false);
    load(&rom);
    assert_eq!(retro_get_memory_size(RETRO_MEMORY_SYSTEM_RAM), 4096);
    let ram = retro_get_memory_data(RETRO_MEMORY_SYSTEM_RAM).cast::<u8>();
    assert!(!ram.is_null());
    let mut av = retro_system_av_info::default();
    retro_get_system_av_info(&mut av);
    assert_eq!((av.geometry.max_width, av.geometry.max_height), (512, 480));
    assert_eq!(
        (av.geometry.base_width, av.geometry.base_height),
        (240, 224)
    );

    let mut host = yukines_bridge::HostSession::new();
    host.load_bytes(&rom, "vt-native.nes").unwrap();
    let advance = |host: &mut yukines_bridge::HostSession, flag, scale: usize| {
        unsafe { ram.add(0xFFF).write(flag) };
        host.system_ram_slice_mut()[0xFFF] = flag;
        for _ in 0..2 {
            retro_run();
            host.step_frame().unwrap();
        }
        let frame = host.frame_view().unwrap();
        let (w, h, stride) = (240 * scale, 224 * scale, 256 * scale);
        assert_eq!(LAST_WIDTH.load(Ordering::Relaxed), w);
        assert_eq!(LAST_HEIGHT.load(Ordering::Relaxed), h);
        assert_eq!(LAST_PITCH.load(Ordering::Relaxed), stride * 4);
        let pixels = VT_VIDEO_PIXELS.lock().unwrap();
        for (row, line) in pixels.chunks_exact(w).enumerate() {
            let offset = (row + 8 * scale) * stride + 8 * scale;
            assert_eq!(line, &frame.pixels[offset..offset + w]);
        }
    };

    advance(&mut host, 0, 1);
    assert!(VT_GEOMETRY.lock().unwrap().is_empty());
    advance(&mut host, 4, 2);
    let mut state = vec![0; retro_serialize_size()];
    assert!(retro_serialize(state.as_mut_ptr().cast(), state.len()));
    advance(&mut host, 0, 1);
    assert!(retro_unserialize(state.as_ptr().cast(), state.len()));
    retro_run();
    assert_eq!(LAST_WIDTH.load(Ordering::Relaxed), 480);
    assert_eq!(LAST_HEIGHT.load(Ordering::Relaxed), 448);
    let events = VT_GEOMETRY.lock().unwrap();
    assert_eq!(
        events
            .iter()
            .map(|g| (g.base_width, g.base_height))
            .collect::<Vec<_>>(),
        [(480, 448), (240, 224), (480, 448)]
    );
    assert!(events
        .iter()
        .all(|g| (g.max_width, g.max_height) == (512, 480)));
    drop(events);
    assert_eq!(CALLBACK_ERRORS.load(Ordering::Relaxed), 0);

    retro_unload_game();
    assert_eq!(retro_get_memory_size(RETRO_MEMORY_SYSTEM_RAM), 0);
    assert!(retro_get_memory_data(RETRO_MEMORY_SYSTEM_RAM).is_null());
}


use std::collections::BTreeMap;

static INTL_TEST_LANG: AtomicU32 = AtomicU32::new(0);
static INTL_TEST_VERSION: AtomicU32 = AtomicU32::new(2);
static INTL_V2_CALLS: AtomicUsize = AtomicUsize::new(0);
static INTL_V1_CALLS: AtomicUsize = AtomicUsize::new(0);
static INTL_LOCAL_FIRST_CAT_DESC: Mutex<String> = Mutex::new(String::new());
static INTL_LOCAL_FIRST_OPT_DESC: Mutex<String> = Mutex::new(String::new());

unsafe extern "C" fn env_intl_frontend(command: u32, data: *mut c_void) -> bool {
    match command {
        RETRO_ENVIRONMENT_GET_CORE_OPTIONS_VERSION => {
            if !data.is_null() {
                unsafe { *data.cast::<u32>() = INTL_TEST_VERSION.load(Ordering::Relaxed) };
            }
            true
        }
        RETRO_ENVIRONMENT_GET_LANGUAGE => {
            if !data.is_null() {
                unsafe { *data.cast::<u32>() = INTL_TEST_LANG.load(Ordering::Relaxed) };
            }
            true
        }
        RETRO_ENVIRONMENT_SET_CORE_OPTIONS_V2_INTL => {
            if data.is_null() {
                record_error(false);
                return false;
            }
            let intl = unsafe { &*data.cast::<retro_core_options_v2_intl>() };
            if intl.us.is_null() || intl.local.is_null() {
                record_error(false);
                return false;
            }
            let us = unsafe { &*intl.us };
            let local = unsafe { &*intl.local };

            let mut cats = 0usize;
            while cats <= 16 {
                let c_us = unsafe { &*us.categories.add(cats) };
                let c_loc = unsafe { &*local.categories.add(cats) };
                if c_us.key.is_null() {
                    record_error(c_loc.key.is_null());
                    break;
                }
                record_error(!c_loc.key.is_null());
                record_error(unsafe { CStr::from_ptr(c_us.key) == CStr::from_ptr(c_loc.key) });
                record_error(!c_loc.desc.is_null() && !c_loc.info.is_null());
                if cats == 0 {
                    *INTL_LOCAL_FIRST_CAT_DESC.lock().unwrap() =
                        unsafe { CStr::from_ptr(c_loc.desc) }
                            .to_string_lossy()
                            .into_owned();
                }
                cats += 1;
            }
            record_error(cats == 5);

            let mut defs = 0usize;
            while defs <= 64 {
                let d_us = unsafe { &*us.definitions.add(defs) };
                let d_loc = unsafe { &*local.definitions.add(defs) };
                if d_us.key.is_null() {
                    record_error(d_loc.key.is_null());
                    break;
                }
                record_error(!d_loc.key.is_null());
                record_error(unsafe { CStr::from_ptr(d_us.key) == CStr::from_ptr(d_loc.key) });
                record_error(!d_loc.desc.is_null() && !d_loc.info.is_null());
                if defs == 0 {
                    *INTL_LOCAL_FIRST_OPT_DESC.lock().unwrap() =
                        unsafe { CStr::from_ptr(d_loc.desc) }
                            .to_string_lossy()
                            .into_owned();
                }
                for (v_us, v_loc) in d_us.values.iter().zip(d_loc.values.iter()) {
                    if v_us.value.is_null() {
                        record_error(v_loc.value.is_null());
                        break;
                    }
                    record_error(!v_loc.value.is_null() && !v_loc.label.is_null());
                    record_error(unsafe {
                        CStr::from_ptr(v_us.value) == CStr::from_ptr(v_loc.value)
                    });
                }
                defs += 1;
            }
            record_error(defs == OPTION_COUNT);
            INTL_V2_CALLS.fetch_add(1, Ordering::Relaxed);
            true
        }
        RETRO_ENVIRONMENT_SET_CORE_OPTIONS_INTL => {
            if data.is_null() {
                record_error(false);
                return false;
            }
            let intl = unsafe { &*data.cast::<retro_core_options_intl>() };
            if intl.us.is_null() || intl.local.is_null() {
                record_error(false);
                return false;
            }
            let mut defs = 0usize;
            while defs <= 64 {
                let d_us = unsafe { &*intl.us.add(defs) };
                let d_loc = unsafe { &*intl.local.add(defs) };
                if d_us.key.is_null() {
                    record_error(d_loc.key.is_null());
                    break;
                }
                record_error(unsafe { CStr::from_ptr(d_us.key) == CStr::from_ptr(d_loc.key) });
                record_error(!d_loc.desc.is_null() && !d_loc.info.is_null());
                defs += 1;
            }
            record_error(defs == OPTION_COUNT);
            INTL_V1_CALLS.fetch_add(1, Ordering::Relaxed);
            true
        }
        _ => true,
    }
}

#[test]
fn core_options_v2_and_v1_intl_provide_aligned_zh_and_ja_translations() {
    let _guard = TestSessionGuard::acquire();
    CALLBACK_ERRORS.store(0, Ordering::Relaxed);
    INTL_V2_CALLS.store(0, Ordering::Relaxed);
    INTL_V1_CALLS.store(0, Ordering::Relaxed);

    INTL_TEST_VERSION.store(2, Ordering::Relaxed);
    INTL_TEST_LANG.store(RETRO_LANGUAGE_CHINESE_SIMPLIFIED, Ordering::Relaxed);
    retro_set_environment(Some(env_intl_frontend));
    assert_eq!(1, INTL_V2_CALLS.load(Ordering::Relaxed));
    assert_eq!("系统", *INTL_LOCAL_FIRST_CAT_DESC.lock().unwrap());
    assert!(INTL_LOCAL_FIRST_OPT_DESC.lock().unwrap().contains("区域"));

    INTL_TEST_LANG.store(RETRO_LANGUAGE_JAPANESE, Ordering::Relaxed);
    retro_set_environment(Some(env_intl_frontend));
    assert_eq!(2, INTL_V2_CALLS.load(Ordering::Relaxed));
    assert_eq!("システム", *INTL_LOCAL_FIRST_CAT_DESC.lock().unwrap());
    assert!(INTL_LOCAL_FIRST_OPT_DESC.lock().unwrap().contains("リージョン"));

    INTL_TEST_VERSION.store(1, Ordering::Relaxed);
    INTL_TEST_LANG.store(RETRO_LANGUAGE_CHINESE_SIMPLIFIED, Ordering::Relaxed);
    retro_set_environment(Some(env_intl_frontend));
    assert_eq!(1, INTL_V1_CALLS.load(Ordering::Relaxed));
    assert_eq!(0, CALLBACK_ERRORS.load(Ordering::Relaxed));
}

static DISPLAY_STATES: Mutex<BTreeMap<String, bool>> = Mutex::new(BTreeMap::new());
static DISPLAY_CALLBACK: Mutex<retro_core_options_update_display_callback_t> = Mutex::new(None);
static EXPANSION_ENABLED: AtomicBool = AtomicBool::new(true);
static STEREO_VAR_ENABLED: AtomicBool = AtomicBool::new(false);

unsafe extern "C" fn env_display_frontend(command: u32, data: *mut c_void) -> bool {
    match command {
        RETRO_ENVIRONMENT_SET_CORE_OPTIONS_UPDATE_DISPLAY_CALLBACK => {
            if !data.is_null() {
                let cb = unsafe { *data.cast::<retro_core_options_update_display_callback>() };
                *DISPLAY_CALLBACK.lock().unwrap() = cb.callback;
            }
            true
        }
        RETRO_ENVIRONMENT_SET_CORE_OPTIONS_DISPLAY => {
            if !data.is_null() {
                let entry = unsafe { *data.cast::<retro_core_option_display>() };
                if !entry.key.is_null() {
                    let key = unsafe { CStr::from_ptr(entry.key) }
                        .to_string_lossy()
                        .into_owned();
                    DISPLAY_STATES.lock().unwrap().insert(key, entry.visible);
                }
            }
            true
        }
        RETRO_ENVIRONMENT_GET_VARIABLE => {
            if data.is_null() {
                return false;
            }
            let var = unsafe { &mut *data.cast::<retro_variable>() };
            if !var.key.is_null()
                && unsafe { CStr::from_ptr(var.key) } == c"yukines_audio_stereo"
            {
                var.value = if STEREO_VAR_ENABLED.load(Ordering::Relaxed) {
                    c"enabled".as_ptr()
                } else {
                    c"disabled".as_ptr()
                };
                return true;
            }
            if !var.key.is_null()
                && unsafe { CStr::from_ptr(var.key) } == c"yukines_expansion_audio"
            {
                var.value = if EXPANSION_ENABLED.load(Ordering::Relaxed) {
                    c"enabled".as_ptr()
                } else {
                    c"disabled".as_ptr()
                };
                return true;
            }
            false
        }
        _ => unsafe { environment(command, data) },
    }
}

#[test]
fn core_options_dynamic_display_tracks_media_console_and_stereo_state() {
    let _guard = TestSessionGuard::acquire();
    DISPLAY_STATES.lock().unwrap().clear();
    *DISPLAY_CALLBACK.lock().unwrap() = None;
    STEREO_VAR_ENABLED.store(false, Ordering::Relaxed);

    retro_set_environment(Some(env_display_frontend));
    retro_set_video_refresh(Some(video));
    retro_set_audio_sample_batch(Some(audio_batch));
    retro_set_input_poll(Some(input_poll));
    retro_set_input_state(Some(input_state));
    retro_init();

    let update_cb = (*DISPLAY_CALLBACK.lock().unwrap())
        .expect("core must register SET_CORE_OPTIONS_UPDATE_DISPLAY_CALLBACK");

    let load_rom = |rom: &[u8], name: &CStr| {
        DISPLAY_STATES.lock().unwrap().clear();
        let info = retro_game_info {
            path: name.as_ptr(),
            data: rom.as_ptr().cast(),
            size: rom.len(),
            meta: std::ptr::null(),
        };
        assert!(retro_load_game(&info));
    };

    // 1. Standard NES cartridge: Game Genie visible; FDS / Stereo Delay / EPSM / VT hidden.
    let std_rom = build(Spec {
        prg_banks16k: 2,
        ..Default::default()
    });
    load_rom(&std_rom, c"standard.nes");
    {
        let states = DISPLAY_STATES.lock().unwrap();
        assert_eq!(states.get("yukines_game_genie"), Some(&true));
        assert_eq!(states.get("yukines_fds_write_protect"), Some(&false));
        assert_eq!(states.get("yukines_floppy_boot"), Some(&false));
        assert_eq!(states.get("yukines_floppy_write_protect"), Some(&false));
        assert_eq!(states.get("yukines_stereo_delay_ms"), Some(&false));
        assert_eq!(states.get("yukines_clean_n163"), Some(&false));
        assert_eq!(states.get("yukines_nsf_duration"), Some(&false));
        assert_eq!(states.get("yukines_epsm_volume"), Some(&false));
        assert_eq!(states.get("yukines_vt03_palette_style"), Some(&false));
        assert_eq!(states.get("yukines_vt32_remove_blueish_cast"), Some(&false));
        assert_eq!(states.get("yukines_vt369_sound_mode"), Some(&false));
    }

    // Toggle Stereo Audio in frontend menu and invoke update_display_callback.
    STEREO_VAR_ENABLED.store(true, Ordering::Relaxed);
    assert!(unsafe { update_cb() });
    assert_eq!(
        DISPLAY_STATES.lock().unwrap().get("yukines_stereo_delay_ms"),
        Some(&true)
    );
    // Calling again with no change must report false.
    assert!(!unsafe { update_cb() });
    retro_unload_game();

    let n163 = build(Spec { mapper: 19, prg_banks16k: 4, ..Default::default() });
    load_rom(&n163, c"n163.nes");
    let visible = || DISPLAY_STATES.lock().unwrap().get("yukines_clean_n163").copied();
    assert_eq!(visible(), Some(true));
    EXPANSION_ENABLED.store(false, Ordering::Relaxed);
    assert!(unsafe { update_cb() });
    assert_eq!(visible(), Some(false));
    EXPANSION_ENABLED.store(true, Ordering::Relaxed);
    assert!(unsafe { update_cb() });
    assert_eq!(visible(), Some(true));
    retro_unload_game();

    let mut music = [0; 129];
    music[..5].copy_from_slice(b"NESM\x1a");
    music[5..14].copy_from_slice(&[2, 1, 1, 0, 0x80, 0, 0x80, 0, 0x80]);
    music[128] = 0x60;
    load_rom(&music, c"track.nsf");
    for option in ["yukines_nsf_duration", "yukines_nsf_fade", "yukines_nsf_silence"] {
        assert_eq!(DISPLAY_STATES.lock().unwrap().get(option), Some(&true));
    }
    retro_run();
    assert_eq!(retro_serialize_size(), 0);
    retro_unload_game();

    // 2. VT03 ROM: only VT03 palette option visible in VT group.
    let vt03_rom = yukines_tests::vt_test_rom(7, 256, 0, &[0x4C, 0x00, 0xE0]);
    load_rom(&vt03_rom, c"vt03.nes");
    {
        let states = DISPLAY_STATES.lock().unwrap();
        assert_eq!(states.get("yukines_vt03_palette_style"), Some(&true));
        assert_eq!(states.get("yukines_vt32_remove_blueish_cast"), Some(&false));
        assert_eq!(states.get("yukines_vt369_sound_mode"), Some(&false));
    }
    retro_unload_game();

    // 3. VT32 ROM: only VT32 blueish cast correction visible in VT group.
    let vt32_rom = yukines_tests::vt_test_rom(9, 296, 0, &[0x4C, 0x00, 0xE0]);
    load_rom(&vt32_rom, c"vt32.nes");
    {
        let states = DISPLAY_STATES.lock().unwrap();
        assert_eq!(states.get("yukines_vt03_palette_style"), Some(&false));
        assert_eq!(states.get("yukines_vt32_remove_blueish_cast"), Some(&true));
        assert_eq!(states.get("yukines_vt369_sound_mode"), Some(&false));
    }
    retro_unload_game();

    // 4. VT369 ROM: only VT369 sound engine visible in VT group.
    let vt369_rom = yukines_tests::vt369_frame_rom(false);
    load_rom(&vt369_rom, c"vt369.nes");
    {
        let states = DISPLAY_STATES.lock().unwrap();
        assert_eq!(states.get("yukines_vt03_palette_style"), Some(&false));
        assert_eq!(states.get("yukines_vt32_remove_blueish_cast"), Some(&false));
        assert_eq!(states.get("yukines_vt369_sound_mode"), Some(&true));
    }
    retro_unload_game();

    // 5. EPSM ROM (NES 2.0 extended console type 4): EPSM volume visible.
    let mut epsm_rom = build(Spec {
        prg_banks16k: 2,
        nes2: true,
        ..Default::default()
    });
    epsm_rom[7] = (epsm_rom[7] & !0x03) | 0x03;
    epsm_rom[13] = 0x04;
    load_rom(&epsm_rom, c"epsm.nes");
    {
        let states = DISPLAY_STATES.lock().unwrap();
        assert_eq!(states.get("yukines_epsm_volume"), Some(&true));
        assert_eq!(states.get("yukines_vt03_palette_style"), Some(&false));
    }
    retro_unload_game();
}

static ALLOW_OPPOSITE_VAR: AtomicBool = AtomicBool::new(false);
static VAR_UPDATED_ONCE: AtomicBool = AtomicBool::new(false);

unsafe extern "C" fn env_four_edge_and_dpad(command: u32, data: *mut c_void) -> bool {
    match command {
        RETRO_ENVIRONMENT_GET_VARIABLE => {
            if data.is_null() {
                return false;
            }
            let var = unsafe { &mut *data.cast::<retro_variable>() };
            if var.key.is_null() {
                return false;
            }
            match unsafe { CStr::from_ptr(var.key) }.to_bytes() {
                b"yukines_overscan_top" => {
                    var.value = c"4".as_ptr();
                    true
                }
                b"yukines_overscan_bottom" => {
                    var.value = c"12".as_ptr();
                    true
                }
                b"yukines_overscan_left" => {
                    var.value = c"8".as_ptr();
                    true
                }
                b"yukines_overscan_right" => {
                    var.value = c"0".as_ptr();
                    true
                }
                b"yukines_aspect_ratio" => {
                    var.value = c"8:7".as_ptr();
                    true
                }
                b"yukines_allow_opposite_directions" => {
                    var.value = if ALLOW_OPPOSITE_VAR.load(Ordering::Relaxed) {
                        c"enabled".as_ptr()
                    } else {
                        c"disabled".as_ptr()
                    };
                    true
                }
                _ => false,
            }
        }
        RETRO_ENVIRONMENT_GET_VARIABLE_UPDATE => {
            if !data.is_null() {
                unsafe {
                    *data.cast::<bool>() = VAR_UPDATED_ONCE.swap(false, Ordering::Relaxed);
                }
            }
            true
        }
        _ => unsafe { environment(command, data) },
    }
}

unsafe extern "C" fn input_state_left_right_both(
    port: u32,
    device: u32,
    _index: u32,
    id: u32,
) -> i16 {
    if port == 0
        && device == RETRO_DEVICE_JOYPAD
        && (id == RETRO_DEVICE_ID_JOYPAD_LEFT || id == RETRO_DEVICE_ID_JOYPAD_RIGHT)
    {
        1
    } else {
        0
    }
}

#[test]
fn four_edge_overscan_8_7_par_and_opposing_dpad_filter_work() {
    let _guard = TestSessionGuard::acquire();
    ALLOW_OPPOSITE_VAR.store(false, Ordering::Relaxed);
    VAR_UPDATED_ONCE.store(false, Ordering::Relaxed);

    retro_set_environment(Some(env_four_edge_and_dpad));
    retro_set_video_refresh(Some(video));
    retro_set_audio_sample_batch(Some(audio_batch));
    retro_set_input_poll(Some(input_poll));
    retro_set_input_state(Some(input_state_left_right_both));
    retro_init();

    // Reads pad 1 via $4016 strobe into $30, then publishes the completed 8-bit
    // snapshot to $31 so frame boundaries never observe a mid-shift byte.
    // Loop:
    //   LDA #$01; STA $4016; LDA #$00; STA $4016
    //   LDX #$08; LDA #$00; STA $30
    // next:
    //   LDA $4016; LSR A; ROR $30; DEX; BNE next
    //   LDA $30; STA $31
    //   JMP $8000
    let mut rom = build(Spec {
        prg_banks16k: 2,
        ..Default::default()
    });
    let code: &[u8] = &[
        0xA9, 0x01, 0x8D, 0x16, 0x40, 0xA9, 0x00, 0x8D, 0x16, 0x40, 0xA2, 0x08, 0xA9, 0x00, 0x85,
        0x30, 0xAD, 0x16, 0x40, 0x4A, 0x66, 0x30, 0xCA, 0xD0, 0xF7, 0xA5, 0x30, 0x85, 0x31, 0x4C,
        0x00, 0x80,
    ];
    rom[16..16 + code.len()].copy_from_slice(code);
    let reset = 16 + 32768 - 4;
    rom[reset] = 0x00;
    rom[reset + 1] = 0x80;

    let info = retro_game_info {
        path: c"overscan_dpad.nes".as_ptr(),
        data: rom.as_ptr().cast(),
        size: rom.len(),
        meta: std::ptr::null(),
    };
    assert!(retro_load_game(&info));

    let mut av = retro_system_av_info::default();
    retro_get_system_av_info(&mut av);
    assert_eq!(248, av.geometry.base_width);
    assert_eq!(224, av.geometry.base_height);
    let expected_par = (248.0f32 * 8.0) / (224.0f32 * 7.0);
    assert!(
        (av.geometry.aspect_ratio - expected_par).abs() < 1e-5,
        "expected 8:7 PAR {expected_par}, got {}",
        av.geometry.aspect_ratio
    );

    // With allow_opposite_directions = disabled, Left+Right (bits 6 & 7) are cancelled.
    retro_run();
    let ram = retro_get_memory_data(RETRO_MEMORY_SYSTEM_RAM).cast::<u8>();
    assert_eq!(0x00, unsafe { *ram.add(0x31) });

    // Enable allow_opposite_directions and notify variable update.
    ALLOW_OPPOSITE_VAR.store(true, Ordering::Relaxed);
    VAR_UPDATED_ONCE.store(true, Ordering::Relaxed);
    retro_run();
    assert_eq!(0xC0, unsafe { *ram.add(0x31) });

    retro_unload_game();
}


static REENTRY_CALLBACK: Mutex<retro_core_options_update_display_callback_t> = Mutex::new(None);
static REENTRY_CALL_COUNT: AtomicUsize = AtomicUsize::new(0);
static REENTRY_FLAG_CLEARED: AtomicBool = AtomicBool::new(false);
static REENTRY_TOP_CROP: AtomicU32 = AtomicU32::new(8);

unsafe extern "C" fn env_reentry_and_flag_clear(command: u32, data: *mut c_void) -> bool {
    match command {
        RETRO_ENVIRONMENT_SET_CORE_OPTIONS_UPDATE_DISPLAY_CALLBACK => {
            if !data.is_null() {
                let cb = unsafe { *data.cast::<retro_core_options_update_display_callback>() };
                *REENTRY_CALLBACK.lock().unwrap() = cb.callback;
                // Synchronously invoke display callback during registration.
                if let Some(f) = cb.callback {
                    REENTRY_CALL_COUNT.fetch_add(1, Ordering::Relaxed);
                    let _ = unsafe { f() };
                }
            }
            true
        }
        RETRO_ENVIRONMENT_SET_CORE_OPTIONS_DISPLAY => {
            // Re-entrantly invoke display callback from inside SET_CORE_OPTIONS_DISPLAY.
            if let Some(f) = *REENTRY_CALLBACK.lock().unwrap() {
                REENTRY_CALL_COUNT.fetch_add(1, Ordering::Relaxed);
                assert!(!unsafe { f() }, "recursive display sync must return false");
            }
            true
        }
        RETRO_ENVIRONMENT_SET_PIXEL_FORMAT => {
            // Invoke display callback synchronously while CORE is held inside retro_load_game.
            if let Some(f) = *REENTRY_CALLBACK.lock().unwrap() {
                REENTRY_CALL_COUNT.fetch_add(1, Ordering::Relaxed);
                let _ = unsafe { f() };
            }
            !data.is_null() && unsafe { *data.cast::<u32>() } == RETRO_PIXEL_FORMAT_XRGB8888
        }
        RETRO_ENVIRONMENT_GET_VARIABLE => {
            // Simulate a frontend that clears GET_VARIABLE_UPDATE on every GET_VARIABLE read.
            REENTRY_FLAG_CLEARED.store(true, Ordering::Relaxed);
            if data.is_null() {
                return false;
            }
            let var = unsafe { &mut *data.cast::<retro_variable>() };
            if var.key.is_null() {
                return false;
            }
            match unsafe { CStr::from_ptr(var.key) }.to_bytes() {
                b"yukines_overscan_top" => {
                    var.value = match REENTRY_TOP_CROP.load(Ordering::Relaxed) {
                        0 => c"0".as_ptr(),
                        4 => c"4".as_ptr(),
                        _ => c"8".as_ptr(),
                    };
                    true
                }
                b"yukines_overscan_bottom" => {
                    var.value = c"0".as_ptr();
                    true
                }
                b"yukines_overscan_left" => {
                    var.value = c"8".as_ptr();
                    true
                }
                b"yukines_overscan_right" => {
                    var.value = c"0".as_ptr();
                    true
                }
                _ => false,
            }
        }
        RETRO_ENVIRONMENT_GET_VARIABLE_UPDATE => {
            if !data.is_null() {
                // Report false once GET_VARIABLE cleared it, testing the core's dirty latch.
                let pending = !REENTRY_FLAG_CLEARED.load(Ordering::Relaxed);
                unsafe { *data.cast::<bool>() = pending };
            }
            true
        }
        _ => unsafe { environment(command, data) },
    }
}

unsafe extern "C" fn video_reentry_check(
    data: *const c_void,
    width: u32,
    height: u32,
    pitch: usize,
) {
    // Invoke display callback synchronously from inside retro_run's video callback.
    if let Some(f) = *REENTRY_CALLBACK.lock().unwrap() {
        REENTRY_CALL_COUNT.fetch_add(1, Ordering::Relaxed);
        let _ = unsafe { f() };
    }
    unsafe { video(data, width, height, pitch) };
    // Verify packed span covers pitch * height cleanly (no OOB past source slice).
    assert!(pitch >= width as usize * 4);
    if !data.is_null() && height > 0 {
        let last_row = unsafe { data.cast::<u8>().add((height as usize - 1) * pitch) };
        let _last_byte = unsafe { *last_row.add(pitch - 1) };
    }
}

#[test]
fn display_callback_reentry_dirty_latch_and_packed_left_crop_buffer_are_safe() {
    let _guard = TestSessionGuard::acquire();
    *REENTRY_CALLBACK.lock().unwrap() = None;
    REENTRY_CALL_COUNT.store(0, Ordering::Relaxed);
    REENTRY_FLAG_CLEARED.store(false, Ordering::Relaxed);
    REENTRY_TOP_CROP.store(8, Ordering::Relaxed);
    LAST_WIDTH.store(0, Ordering::Relaxed);
    LAST_HEIGHT.store(0, Ordering::Relaxed);
    LAST_PITCH.store(0, Ordering::Relaxed);

    retro_set_environment(Some(env_reentry_and_flag_clear));
    retro_set_video_refresh(Some(video_reentry_check));
    retro_set_audio_sample_batch(Some(audio_batch));
    retro_set_input_poll(Some(input_poll));
    retro_set_input_state(Some(input_state));
    retro_init();

    // Sample rate must already be 48000 Hz before any game is loaded.
    let mut pre_av = retro_system_av_info::default();
    retro_get_system_av_info(&mut pre_av);
    assert_eq!(48_000.0, pre_av.timing.sample_rate);

    // Load VT369 frame ROM with left=8, bottom=0 so both 256x240 and 512x480 must pack.
    let rom = yukines_tests::vt369_frame_rom(false);
    let info = retro_game_info {
        path: c"reentry_vt369.nes".as_ptr(),
        data: rom.as_ptr().cast(),
        size: rom.len(),
        meta: std::ptr::null(),
    };
    assert!(retro_load_game(&info));

    // left=8, right=0, top=8, bottom=0 => 248x232, packed pitch = 248 * 4 = 992.
    retro_run();
    assert_eq!(248, LAST_WIDTH.load(Ordering::Relaxed));
    assert_eq!(232, LAST_HEIGHT.load(Ordering::Relaxed));
    assert_eq!(248 * 4, LAST_PITCH.load(Ordering::Relaxed));

    // Change a non-stereo option and let display callback clear GET_VARIABLE_UPDATE.
    REENTRY_TOP_CROP.store(0, Ordering::Relaxed);
    REENTRY_FLAG_CLEARED.store(false, Ordering::Relaxed);
    let cb = (*REENTRY_CALLBACK.lock().unwrap()).unwrap();
    let _ = unsafe { cb() };
    assert!(REENTRY_FLAG_CLEARED.load(Ordering::Relaxed));
    // Core's dirty latch must still pick up top=0 on next retro_run -> 248x240 packed.
    retro_run();
    assert_eq!(248, LAST_WIDTH.load(Ordering::Relaxed));
    assert_eq!(240, LAST_HEIGHT.load(Ordering::Relaxed));
    assert_eq!(248 * 4, LAST_PITCH.load(Ordering::Relaxed));

    // Switch VT369 into 512x480 hi-res: left=16, bottom=0 => 496x480 packed pitch = 496 * 4.
    let ram = retro_get_memory_data(RETRO_MEMORY_SYSTEM_RAM).cast::<u8>();
    unsafe { ram.add(0xFFF).write(4) };
    retro_run();
    retro_run();
    assert_eq!(496, LAST_WIDTH.load(Ordering::Relaxed));
    assert_eq!(480, LAST_HEIGHT.load(Ordering::Relaxed));
    assert_eq!(496 * 4, LAST_PITCH.load(Ordering::Relaxed));

    // Verify soft reset and unload keep 48 kHz and do not deadlock.
    retro_reset();
    let mut post_av = retro_system_av_info::default();
    retro_get_system_av_info(&mut post_av);
    assert_eq!(48_000.0, post_av.timing.sample_rate);
    assert!(REENTRY_CALL_COUNT.load(Ordering::Relaxed) >= 4);

    retro_unload_game();
}

static FDS_SYS_DIR: AtomicPtr<c_char> = AtomicPtr::new(std::ptr::null_mut());
static FDS_DISK_INTERFACE: AtomicPtr<retro_disk_control_ext_callback> =
    AtomicPtr::new(std::ptr::null_mut());

unsafe extern "C" fn env_gg_enabled_fds(command: u32, data: *mut c_void) -> bool {
    unsafe { env_fds_with_option(command, data, c"yukines_game_genie") }
}

unsafe extern "C" fn env_auto_insert_fds(command: u32, data: *mut c_void) -> bool {
    unsafe { env_fds_with_option(command, data, c"yukines_fds_auto_insert") }
}

unsafe fn env_fds_with_option(command: u32, data: *mut c_void, enabled_key: &CStr) -> bool {
    match command {
        RETRO_ENVIRONMENT_SET_DISK_CONTROL_EXT_INTERFACE => {
            FDS_DISK_INTERFACE.store(data.cast(), Ordering::Relaxed);
            true
        }
        RETRO_ENVIRONMENT_GET_SYSTEM_DIRECTORY => {
            if !data.is_null() {
                unsafe {
                    *data.cast::<*const c_char>() = FDS_SYS_DIR.load(Ordering::Relaxed);
                }
            }
            true
        }
        RETRO_ENVIRONMENT_GET_VARIABLE => {
            if data.is_null() {
                return false;
            }
            let var = unsafe { &mut *data.cast::<retro_variable>() };
            if !var.key.is_null() && unsafe { CStr::from_ptr(var.key) } == enabled_key {
                var.value = c"enabled".as_ptr();
                return true;
            }
            false
        }
        _ => unsafe { env_display_frontend(command, data) },
    }
}

fn two_sided_fds_image() -> Vec<u8> {
    let mut fds = vec![0u8; 16 + 2 * 65_500];
    fds[0..4].copy_from_slice(b"FDS\x1A");
    fds[4] = 2;
    for (side, bytes) in fds[16..].chunks_exact_mut(65_500).enumerate() {
        bytes[0] = 1;
        bytes[1..15].copy_from_slice(b"*NINTENDO-HVC*");
        bytes[21] = side as u8;
    }
    fds
}

#[test]
fn fds_auto_insert_updates_disk_control_after_unserialize() {
    let _guard = TestSessionGuard::acquire();
    let dir = std::env::temp_dir().join(format!("yukines_fds_auto_insert_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let bios_path = dir.join("disksys.rom");
    let mut bios = vec![0xEAu8; 8192];
    // Start a scan, wait for the drive to become ready, then stop and
    // poll for ejection as a game requesting a side change would.
    let code = [
        0xA9, 1, 0x8D, 0x23, 0x40, // enable drive
        0xA9, 5, 0x8D, 0x25, 0x40, // motor on, read mode
        0xAD, 0x32, 0x40, 0x29, 2, 0xD0, 0xF9, // wait for $4032.1 to clear
        0xA9, 4, 0x8D, 0x25, 0x40, // motor off
        0xAD, 0x32, 0x40, 0x4C, 0x16, 0xE0, // poll $4032
    ];
    bios[..code.len()].copy_from_slice(&code);
    bios[0x1FFC..0x1FFE].copy_from_slice(&[0x00, 0xE0]);
    std::fs::write(&bios_path, bios).unwrap();
    let dir_c = CString::new(dir.to_string_lossy().as_ref()).unwrap();
    FDS_SYS_DIR.store(dir_c.as_ptr().cast_mut(), Ordering::Relaxed);

    retro_set_environment(Some(env_auto_insert_fds));
    retro_init();
    let fds = two_sided_fds_image();
    let info = retro_game_info {
        path: c"test.fds".as_ptr(),
        data: fds.as_ptr().cast(),
        size: fds.len(),
        meta: std::ptr::null(),
    };
    assert!(retro_load_game(&info));
    let disk = FDS_DISK_INTERFACE.load(Ordering::Relaxed);
    assert!(!disk.is_null());
    let disk = unsafe { &*disk };
    let get_eject_state = disk.get_eject_state.unwrap();
    let get_image_index = disk.get_image_index.unwrap();
    let set_image_index = disk.set_image_index.unwrap();
    for _ in 0..24 {
        retro_run();
    }
    assert!(!unsafe { get_eject_state() });
    for _ in 0..77 {
        retro_run();
    }
    assert!(unsafe { get_eject_state() });
    let mut state = vec![0; retro_serialize_size()];
    assert!(retro_serialize(state.as_mut_ptr().cast(), state.len()));
    for _ in 0..77 {
        retro_run();
    }
    assert!(!unsafe { get_eject_state() });
    for _ in 0..60 {
        retro_run();
        assert!(!unsafe { get_eject_state() });
    }

    assert!(retro_unserialize(state.as_ptr().cast(), state.len()));
    assert!(unsafe { get_eject_state() });
    for _ in 0..77 {
        retro_run();
    }
    assert!(!unsafe { get_eject_state() });
    assert_eq!(unsafe { get_image_index() }, 0);
    assert!(!unsafe { set_image_index(1) });

    retro_unload_game();
    FDS_SYS_DIR.store(std::ptr::null_mut(), Ordering::Relaxed);
    std::fs::remove_file(bios_path).unwrap();
    std::fs::remove_dir(dir).unwrap();
}

#[test]
fn game_genie_enabled_does_not_block_fds_and_visibility_resets_on_unload() {
    let _guard = TestSessionGuard::acquire();
    DISPLAY_STATES.lock().unwrap().clear();
    let dir = std::env::temp_dir().join(format!("yukines_fds_gg_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // Minimal 8 KiB FDS BIOS (`disksys.rom`); intentionally omit `gamegenie.nes`.
    let mut bios = vec![0xEAu8; 8192];
    bios[0x1FFC] = 0x00;
    bios[0x1FFD] = 0xE0;
    std::fs::write(dir.join("disksys.rom"), &bios).unwrap();
    let dir_c = CString::new(dir.to_string_lossy().as_ref()).unwrap();
    FDS_SYS_DIR.store(dir_c.as_ptr().cast_mut(), Ordering::Relaxed);

    retro_set_environment(Some(env_gg_enabled_fds));
    retro_set_video_refresh(Some(video));
    retro_set_audio_sample_batch(Some(audio_batch));
    retro_set_input_poll(Some(input_poll));
    retro_set_input_state(Some(input_state));
    retro_init();

    // Initial no-content snapshot should already have been published during set_environment.
    assert_eq!(
        DISPLAY_STATES.lock().unwrap().get("yukines_fds_write_protect"),
        Some(&false)
    );

    let fds = two_sided_fds_image();
    let info = retro_game_info {
        path: c"test.fds".as_ptr(),
        data: fds.as_ptr().cast(),
        size: fds.len(),
        meta: std::ptr::null(),
    };
    assert!(
        retro_load_game(&info),
        "FDS must load even when yukines_game_genie is enabled without gamegenie.nes"
    );
    {
        let states = DISPLAY_STATES.lock().unwrap();
        assert_eq!(states.get("yukines_game_genie"), Some(&false));
        assert_eq!(states.get("yukines_fds_write_protect"), Some(&true));
    }

    // Loading a state with side B inserted updates the frontend's disk status.
    let disk = FDS_DISK_INTERFACE.load(Ordering::Relaxed);
    assert!(!disk.is_null());
    let disk = unsafe { &*disk };
    let set_eject_state = disk.set_eject_state.unwrap();
    let set_image_index = disk.set_image_index.unwrap();
    let get_eject_state = disk.get_eject_state.unwrap();
    let get_image_index = disk.get_image_index.unwrap();
    unsafe {
        assert!(set_eject_state(true));
        assert!(set_image_index(1));
        assert!(set_eject_state(false));
    }
    let mut state = vec![0; retro_serialize_size()];
    assert!(retro_serialize(state.as_mut_ptr().cast(), state.len()));
    unsafe {
        assert!(set_eject_state(true));
        assert!(set_image_index(0));
        assert!(get_eject_state());
    }
    assert!(retro_unserialize(state.as_ptr().cast(), state.len()));
    unsafe {
        assert!(!get_eject_state());
        assert_eq!(get_image_index(), 1);
    }

    // Unloading must reset FDS visibility back to no-content defaults.
    retro_unload_game();
    {
        let states = DISPLAY_STATES.lock().unwrap();
        assert_eq!(states.get("yukines_fds_write_protect"), Some(&false));
        assert_eq!(states.get("yukines_game_genie"), Some(&true));
    }

    // VS System ROM hides Game Genie; VT09 shows VT03 palette curve.
    let mut vs_rom = build(Spec {
        prg_banks16k: 2,
        nes2: true,
        ..Default::default()
    });
    vs_rom[7] = (vs_rom[7] & !0x03) | 0x01;
    let vs_info = retro_game_info {
        path: c"vs.nes".as_ptr(),
        data: vs_rom.as_ptr().cast(),
        size: vs_rom.len(),
        meta: std::ptr::null(),
    };
    assert!(retro_load_game(&vs_info));
    assert_eq!(
        DISPLAY_STATES.lock().unwrap().get("yukines_game_genie"),
        Some(&false)
    );
    retro_unload_game();

    let vt09_rom = yukines_tests::vt_test_rom(8, 256, 0, &[0x4C, 0x00, 0xE0]);
    let vt09_info = retro_game_info {
        path: c"vt09.nes".as_ptr(),
        data: vt09_rom.as_ptr().cast(),
        size: vt09_rom.len(),
        meta: std::ptr::null(),
    };
    assert!(retro_load_game(&vt09_info));
    assert_eq!(
        DISPLAY_STATES
            .lock()
            .unwrap()
            .get("yukines_vt03_palette_style"),
        Some(&true)
    );
    retro_unload_game();

    FDS_SYS_DIR.store(std::ptr::null_mut(), Ordering::Relaxed);
    FDS_DISK_INTERFACE.store(std::ptr::null_mut(), Ordering::Relaxed);
    let _ = std::fs::remove_dir_all(&dir);
}


static OVERLAP_UNLOAD_ON_GET_VAR: AtomicBool = AtomicBool::new(false);
static OVERLAP_REJECT_PIXEL_FMT: AtomicBool = AtomicBool::new(false);
static OVERLAP_INITIAL_STEREO: AtomicBool = AtomicBool::new(false);
static OVERLAP_OVERCLOCK: AtomicBool = AtomicBool::new(false);
static OVERLAP_EXPANSION_NONE: AtomicBool = AtomicBool::new(false);
static OVERLAP_EXPANSION_CITY: AtomicBool = AtomicBool::new(false);
static OVERLAP_EXPANSION_HYPER: AtomicBool = AtomicBool::new(false);
static OVERLAP_VAR_DIRTY: AtomicBool = AtomicBool::new(false);

unsafe extern "C" fn env_second_round_fixes(command: u32, data: *mut c_void) -> bool {
    match command {
        RETRO_ENVIRONMENT_SET_PIXEL_FORMAT => {
            if OVERLAP_REJECT_PIXEL_FMT.load(Ordering::Relaxed) {
                return false;
            }
            !data.is_null() && unsafe { *data.cast::<u32>() } == RETRO_PIXEL_FORMAT_XRGB8888
        }
        RETRO_ENVIRONMENT_GET_VARIABLE => {
            if OVERLAP_UNLOAD_ON_GET_VAR.swap(false, Ordering::AcqRel) {
                // Simulate an unload overlapping an in-flight display callback GET_VARIABLE.
                retro_unload_game();
            }
            if data.is_null() {
                return false;
            }
            let var = unsafe { &mut *data.cast::<retro_variable>() };
            if var.key.is_null() {
                return false;
            }
            match unsafe { CStr::from_ptr(var.key) }.to_bytes() {
                b"yukines_audio_stereo" if OVERLAP_INITIAL_STEREO.load(Ordering::Relaxed) => {
                    var.value = c"enabled".as_ptr();
                    true
                }
                b"yukines_overclock" if OVERLAP_OVERCLOCK.load(Ordering::Relaxed) => {
                    var.value = c"400".as_ptr();
                    true
                }
                b"yukines_expansion_device" => {
                    if OVERLAP_EXPANSION_NONE.load(Ordering::Relaxed) {
                        var.value = c"none".as_ptr();
                        true
                    } else if OVERLAP_EXPANSION_CITY.load(Ordering::Relaxed) {
                        var.value = c"city_patrolman".as_ptr();
                        true
                    } else if OVERLAP_EXPANSION_HYPER.load(Ordering::Relaxed) {
                        var.value = c"konami_hyper_shot".as_ptr();
                        true
                    } else {
                        false
                    }
                }
                _ => false,
            }
        }
        RETRO_ENVIRONMENT_GET_VARIABLE_UPDATE => {
            if !data.is_null() {
                unsafe {
                    *data.cast::<bool>() = OVERLAP_VAR_DIRTY.swap(false, Ordering::AcqRel);
                }
            }
            true
        }
        _ => unsafe { env_display_frontend(command, data) },
    }
}

static CITY_TRIGGER_PRESSED: AtomicBool = AtomicBool::new(false);
static CITY_RELOAD_PRESSED: AtomicBool = AtomicBool::new(false);
static CITY_OFFSCREEN_SENTINEL: AtomicBool = AtomicBool::new(false);

unsafe extern "C" fn input_state_city_patrolman(
    port: u32,
    device: u32,
    _index: u32,
    id: u32,
) -> i16 {
    if port == 0 && device == RETRO_DEVICE_LIGHTGUN {
        match id {
            RETRO_DEVICE_ID_LIGHTGUN_IS_OFFSCREEN => 0,
            RETRO_DEVICE_ID_LIGHTGUN_SCREEN_X => {
                if CITY_OFFSCREEN_SENTINEL.load(Ordering::Relaxed) {
                    i16::MIN
                } else {
                    0
                }
            }
            RETRO_DEVICE_ID_LIGHTGUN_SCREEN_Y => {
                if CITY_OFFSCREEN_SENTINEL.load(Ordering::Relaxed) {
                    i16::MIN
                } else {
                    0
                }
            }
            RETRO_DEVICE_ID_LIGHTGUN_TRIGGER => i16::from(CITY_TRIGGER_PRESSED.load(Ordering::Relaxed)),
            RETRO_DEVICE_ID_LIGHTGUN_RELOAD => i16::from(CITY_RELOAD_PRESSED.load(Ordering::Relaxed)),
            _ => 0,
        }
    } else if port == 0 && device == RETRO_DEVICE_JOYPAD && id == RETRO_DEVICE_ID_JOYPAD_A {
        1
    } else {
        0
    }
}

#[test]
fn overlapping_unload_initial_stereo_rejected_load_and_overclock_audio_pacing() {
    let _guard = TestSessionGuard::acquire();
    DISPLAY_STATES.lock().unwrap().clear();
    *DISPLAY_CALLBACK.lock().unwrap() = None;
    OVERLAP_UNLOAD_ON_GET_VAR.store(false, Ordering::Relaxed);
    OVERLAP_REJECT_PIXEL_FMT.store(false, Ordering::Relaxed);
    OVERLAP_INITIAL_STEREO.store(true, Ordering::Relaxed);
    OVERLAP_OVERCLOCK.store(false, Ordering::Relaxed);
    OVERLAP_EXPANSION_NONE.store(false, Ordering::Relaxed);
    OVERLAP_EXPANSION_CITY.store(false, Ordering::Relaxed);
    OVERLAP_EXPANSION_HYPER.store(false, Ordering::Relaxed);
    OVERLAP_VAR_DIRTY.store(false, Ordering::Relaxed);

    // 1. Initial registration must preserve saved stereo=enabled visibility.
    retro_set_environment(Some(env_second_round_fixes));
    retro_set_video_refresh(Some(video));
    retro_set_audio_sample_batch(Some(audio_batch));
    retro_set_input_poll(Some(input_poll));
    retro_set_input_state(Some(input_state));
    retro_init();
    assert_eq!(
        DISPLAY_STATES.lock().unwrap().get("yukines_stereo_delay_ms"),
        Some(&true)
    );

    // 2. Rejected pixel-format negotiation must still report 48 kHz when unloaded.
    OVERLAP_REJECT_PIXEL_FMT.store(true, Ordering::Relaxed);
    let std_rom = build(Spec {
        prg_banks16k: 2,
        ..Default::default()
    });
    let info = retro_game_info {
        path: c"reject.nes".as_ptr(),
        data: std_rom.as_ptr().cast(),
        size: std_rom.len(),
        meta: std::ptr::null(),
    };
    assert!(!retro_load_game(&info));
    let mut av = retro_system_av_info::default();
    retro_get_system_av_info(&mut av);
    assert_eq!(48_000.0, av.timing.sample_rate);
    OVERLAP_REJECT_PIXEL_FMT.store(false, Ordering::Relaxed);

    // 3. Overlapping unload during display callback GET_VARIABLE must leave no-content visibility.
    let vt369_rom = yukines_tests::vt369_frame_rom(false);
    let vt_info = retro_game_info {
        path: c"overlap_vt369.nes".as_ptr(),
        data: vt369_rom.as_ptr().cast(),
        size: vt369_rom.len(),
        meta: std::ptr::null(),
    };
    assert!(retro_load_game(&vt_info));
    assert_eq!(
        DISPLAY_STATES.lock().unwrap().get("yukines_vt369_sound_mode"),
        Some(&true)
    );
    let update_cb = (*DISPLAY_CALLBACK.lock().unwrap()).unwrap();
    OVERLAP_UNLOAD_ON_GET_VAR.store(true, Ordering::Release);
    let _ = unsafe { update_cb() };
    assert_eq!(
        DISPLAY_STATES.lock().unwrap().get("yukines_vt369_sound_mode"),
        Some(&false),
        "stale VT369 visibility must not overwrite concurrent unload"
    );
    assert_eq!(
        DISPLAY_STATES.lock().unwrap().get("yukines_game_genie"),
        Some(&true)
    );

    // 4. Overclock +400 must preserve stock ~800 samples/frame at 48 kHz NTSC.
    OVERLAP_INITIAL_STEREO.store(false, Ordering::Relaxed);
    OVERLAP_OVERCLOCK.store(true, Ordering::Relaxed);
    let mut oc_rom = build(Spec {
        prg_banks16k: 2,
        ..Default::default()
    });
    let loop_code: &[u8] = &[0x4C, 0x00, 0x80];
    oc_rom[16..16 + loop_code.len()].copy_from_slice(loop_code);
    let reset = 16 + 32768 - 4;
    oc_rom[reset] = 0x00;
    oc_rom[reset + 1] = 0x80;
    let oc_info = retro_game_info {
        path: c"overclock400.nes".as_ptr(),
        data: oc_rom.as_ptr().cast(),
        size: oc_rom.len(),
        meta: std::ptr::null(),
    };
    assert!(retro_load_game(&oc_info));
    // Warm up one frame so the measurement covers 10 full steady-state frames.
    retro_run();
    AUDIO_FRAMES.store(0, Ordering::Relaxed);
    for _ in 0..10 {
        retro_run();
    }
    let frames = AUDIO_FRAMES.load(Ordering::Relaxed);
    assert!(
        (7980..=8030).contains(&frames),
        "expected ~8008 audio frames over 10 steady NTSC frames at +400 overclock, got {frames}"
    );
    retro_unload_game();
}

#[test]
fn city_patrolman_trigger_reload_and_unserialize_expansion_reconcile() {
    let _guard = TestSessionGuard::acquire();
    OVERLAP_UNLOAD_ON_GET_VAR.store(false, Ordering::Relaxed);
    OVERLAP_REJECT_PIXEL_FMT.store(false, Ordering::Relaxed);
    OVERLAP_INITIAL_STEREO.store(false, Ordering::Relaxed);
    OVERLAP_OVERCLOCK.store(false, Ordering::Relaxed);
    OVERLAP_EXPANSION_NONE.store(false, Ordering::Relaxed);
    OVERLAP_EXPANSION_CITY.store(true, Ordering::Relaxed);
    OVERLAP_EXPANSION_HYPER.store(false, Ordering::Relaxed);
    OVERLAP_VAR_DIRTY.store(false, Ordering::Relaxed);
    CITY_TRIGGER_PRESSED.store(false, Ordering::Relaxed);
    CITY_RELOAD_PRESSED.store(false, Ordering::Relaxed);
    CITY_OFFSCREEN_SENTINEL.store(false, Ordering::Relaxed);

    retro_set_environment(Some(env_second_round_fixes));
    retro_set_video_refresh(Some(video));
    retro_set_audio_sample_batch(Some(audio_batch));
    retro_set_input_poll(Some(input_poll));
    retro_set_input_state(Some(input_state_city_patrolman));
    retro_init();
    retro_set_controller_port_device(0, RETRO_DEVICE_LIGHTGUN);

    // Polls City Patrolman once per NMI (spaced > 8192 cycles apart):
    //   LDA #$02; STA $4016 (latches report)
    //   8 reads of $4016 (coords), 9th read -> $30 (bit0=trigger, bit1=reload), 10th read -> $31 (bit0=onscreen)
    let mut rom = build(Spec {
        prg_banks16k: 2,
        ..Default::default()
    });
    // Reset at $8000: enable NMI ($80 -> $2000), idle loop.
    let reset_code: &[u8] = &[0xA9, 0x80, 0x8D, 0x00, 0x20, 0x4C, 0x05, 0x80];
    rom[16..16 + reset_code.len()].copy_from_slice(reset_code);
    // NMI at $8100:
    //   LDA #$02; STA $4016
    //   LDX #$08; loop: LDA $4016; DEX; BNE loop
    //   LDA $4016; AND #$03; STA $30
    //   LDA $4016; AND #$01; STA $31
    //   RTI
    let nmi_code: &[u8] = &[
        0xA9, 0x02, 0x8D, 0x16, 0x40, 0xA2, 0x08, 0xAD, 0x16, 0x40, 0xCA, 0xD0, 0xFA, 0xAD, 0x16,
        0x40, 0x29, 0x03, 0x85, 0x30, 0xAD, 0x16, 0x40, 0x29, 0x01, 0x85, 0x31, 0x40,
    ];
    rom[16 + 0x100..16 + 0x100 + nmi_code.len()].copy_from_slice(nmi_code);
    let vec_base = 16 + 32768 - 6;
    rom[vec_base] = 0x00;
    rom[vec_base + 1] = 0x81; // NMI -> $8100
    rom[vec_base + 2] = 0x00;
    rom[vec_base + 3] = 0x80; // RESET -> $8000

    let info = retro_game_info {
        path: c"city_patrolman.nes".as_ptr(),
        data: rom.as_ptr().cast(),
        size: rom.len(),
        meta: std::ptr::null(),
    };
    assert!(retro_load_game(&info));
    let ram = retro_get_memory_data(RETRO_MEMORY_SYSTEM_RAM).cast::<u8>();

    // Warm up two frames for NMI.
    retro_run();
    retro_run();
    assert_eq!(0x00, unsafe { *ram.add(0x30) });
    assert_eq!(0x01, unsafe { *ram.add(0x31) });

    // Trigger only -> bit 0 set.
    CITY_TRIGGER_PRESSED.store(true, Ordering::Relaxed);
    CITY_RELOAD_PRESSED.store(false, Ordering::Relaxed);
    retro_run();
    assert_eq!(0x01, unsafe { *ram.add(0x30) });

    // Reload only -> bit 1 set.
    CITY_TRIGGER_PRESSED.store(false, Ordering::Relaxed);
    CITY_RELOAD_PRESSED.store(true, Ordering::Relaxed);
    retro_run();
    assert_eq!(0x02, unsafe { *ram.add(0x30) });

    // Off-screen sentinel i16::MIN with IS_OFFSCREEN=0 must report off-screen (bit 0 = 0).
    CITY_OFFSCREEN_SENTINEL.store(true, Ordering::Relaxed);
    retro_run();
    assert_eq!(0x00, unsafe { *ram.add(0x31) });

    // Save state with City Patrolman connected, switch menu to None, then load state:
    // retro_unserialize must reconcile active expansion device back to None.
    let mut state = vec![0u8; retro_serialize_size()];
    assert!(retro_serialize(state.as_mut_ptr().cast(), state.len()));
    OVERLAP_EXPANSION_CITY.store(false, Ordering::Relaxed);
    OVERLAP_EXPANSION_NONE.store(true, Ordering::Relaxed);
    OVERLAP_VAR_DIRTY.store(true, Ordering::Relaxed);
    retro_run();
    // Restore state while menu still asks for None.
    assert!(retro_unserialize(state.as_ptr().cast(), state.len()));
    CITY_TRIGGER_PRESSED.store(true, Ordering::Relaxed);
    CITY_RELOAD_PRESSED.store(true, Ordering::Relaxed);
    CITY_OFFSCREEN_SENTINEL.store(false, Ordering::Relaxed);
    retro_run();
    // Without City Patrolman connected, $4016 reads standard port 0 (bit 1 = 0, no reload bit).
    assert_eq!(0x00, unsafe { *ram.add(0x30) } & 0x02);

    retro_unload_game();
}


static COMBINED_VIDEO_TRIGGER: AtomicBool = AtomicBool::new(false);

unsafe extern "C" fn video_combined_reentry(
    data: *const c_void,
    width: u32,
    height: u32,
    pitch: usize,
) {
    unsafe { video(data, width, height, pitch) };
    if COMBINED_VIDEO_TRIGGER.swap(false, Ordering::AcqRel) {
        // Trigger display callback while CORE is held inside retro_run's video callback;
        // arm unload-on-GET_VARIABLE so the deferred drain runs unload safely after CORE unlocks.
        OVERLAP_UNLOAD_ON_GET_VAR.store(true, Ordering::Release);
        if let Some(cb) = *DISPLAY_CALLBACK.lock().unwrap() {
            let _ = unsafe { cb() };
        }
    }
}

#[test]
fn video_to_display_to_unload_combined_reentry_does_not_deadlock() {
    let _guard = TestSessionGuard::acquire();
    DISPLAY_STATES.lock().unwrap().clear();
    *DISPLAY_CALLBACK.lock().unwrap() = None;
    COMBINED_VIDEO_TRIGGER.store(false, Ordering::Relaxed);
    OVERLAP_UNLOAD_ON_GET_VAR.store(false, Ordering::Relaxed);
    OVERLAP_REJECT_PIXEL_FMT.store(false, Ordering::Relaxed);
    OVERLAP_INITIAL_STEREO.store(false, Ordering::Relaxed);
    OVERLAP_OVERCLOCK.store(false, Ordering::Relaxed);
    OVERLAP_EXPANSION_NONE.store(false, Ordering::Relaxed);
    OVERLAP_EXPANSION_CITY.store(false, Ordering::Relaxed);
    OVERLAP_EXPANSION_HYPER.store(false, Ordering::Relaxed);

    retro_set_environment(Some(env_second_round_fixes));
    retro_set_video_refresh(Some(video_combined_reentry));
    retro_set_audio_sample_batch(Some(audio_batch));
    retro_set_input_poll(Some(input_poll));
    retro_set_input_state(Some(input_state));
    retro_init();

    let vt369_rom = yukines_tests::vt369_frame_rom(false);
    let info = retro_game_info {
        path: c"combined_reentry.nes".as_ptr(),
        data: vt369_rom.as_ptr().cast(),
        size: vt369_rom.len(),
        meta: std::ptr::null(),
    };
    assert!(retro_load_game(&info));
    assert_eq!(
        DISPLAY_STATES.lock().unwrap().get("yukines_vt369_sound_mode"),
        Some(&true)
    );

    COMBINED_VIDEO_TRIGGER.store(true, Ordering::Release);
    retro_run();

    // Deferred drain ran after CORE released, triggered unload inside GET_VARIABLE,
    // and resynced visibility to no-content without deadlocking.
    assert_eq!(0, retro_get_memory_size(RETRO_MEMORY_SYSTEM_RAM));
    assert_eq!(
        DISPLAY_STATES.lock().unwrap().get("yukines_vt369_sound_mode"),
        Some(&false)
    );
    assert_eq!(
        DISPLAY_STATES.lock().unwrap().get("yukines_game_genie"),
        Some(&true)
    );
}

#[test]
fn overclock_scanlines_keep_cpu_visible_hardware_running_and_expansion_reconciles_auto_and_mat() {
    use yukines_bridge::{ExpansionDevice, HostSession};
    use yukines_core::Emulator;

    // 1. VT32 ALU $4136 busy counter must complete during an inserted overclock scanline.
    let vt32_rom = yukines_tests::vt_test_rom(9, 296, 0, &[0x4C, 0x00, 0xE0]);
    let mut emu = Emulator::new();
    emu.load_rom_from_bytes(&vt32_rom, "vt32_oc.nes").unwrap();
    emu.bus_mut().ppu.overclock_extra_lines = 100;
    emu.bus_mut().ppu.scanline = 265;
    assert!(emu.bus().ppu.is_overclock_scanline());
    emu.bus_mut().cpu_write(0x4134, 6, 0);
    emu.bus_mut().cpu_write(0x4135, 0, 0);
    assert!(emu.bus_mut().cpu_read(0x4136, 0) > 0);
    for _ in 0..20 {
        emu.bus_mut().tick_apu();
    }
    assert_eq!(
        0,
        emu.bus_mut().cpu_read(0x4136, 0),
        "VT32 ALU busy counter must decrement during overclock scanlines"
    );

    // 2. EPSM $4016 writes must commit during overclock scanlines and strobe phase matches stock.
    let mut epsm_rom = build(Spec {
        prg_banks16k: 2,
        nes2: true,
        ..Default::default()
    });
    epsm_rom[7] = (epsm_rom[7] & !0x03) | 0x03;
    epsm_rom[13] = 0x04;
    let mut epsm_emu = Emulator::new();
    epsm_emu
        .load_rom_from_bytes(&epsm_rom, "epsm_oc.nes")
        .unwrap();
    epsm_emu.bus_mut().ppu.overclock_extra_lines = 100;
    epsm_emu.bus_mut().ppu.scanline = 265;
    // Start on GET cycle (`put_cycle == false`), latch controller strobe and queue EPSM out pin.
    epsm_emu.bus_mut().apu.put_cycle = false;
    epsm_emu.bus_mut().input.controller1.set_buttons(0x01);
    epsm_emu.bus_mut().cpu_write(0x4016, 0x01, 0);
    epsm_emu.bus_mut().tick_apu();
    assert!(
        epsm_emu.bus().input.controller_strobed,
        "controller strobe must latch on GET cycle before put_cycle flips"
    );
    assert!(epsm_emu.bus().apu.put_cycle);
    // No extra audio samples should be emitted during overclock scanlines.
    assert_eq!(0, epsm_emu.bus().apu.available());

    // 3. `expansion_matches_config` detects both Auto vs None-saved Hyper Shot and Family Trainer.
    let mut hyper_rom = build(Spec {
        prg_banks16k: 2,
        nes2: true,
        ..Default::default()
    });
    hyper_rom[15] = 0x12; // Konami Hyper Shot
    let mut session = HostSession::new();
    let mut boot = session.boot_config().clone();
    boot.expansion_device = ExpansionDevice::None;
    session.set_boot_config(boot);
    session.load_bytes(&hyper_rom, "hyper.nes").unwrap();
    let saved_with_none = session.save_state().unwrap();

    let mut boot = session.boot_config().clone();
    boot.expansion_device = ExpansionDevice::Auto;
    session.set_boot_config(boot);
    session.reconnect_devices();
    assert!(session.expansion_matches_config());
    session.load_state(&saved_with_none).unwrap();
    assert!(
        !session.expansion_matches_config(),
        "Auto must detect a state saved with None overriding a header-selected Hyper Shot"
    );

    let mut mat_rom = build(Spec {
        prg_banks16k: 2,
        nes2: true,
        ..Default::default()
    });
    mat_rom[15] = 0x0D; // Family Trainer Mat
    let mut mat_session = HostSession::new();
    mat_session.load_bytes(&mat_rom, "mat.nes").unwrap();
    let saved_with_mat = mat_session.save_state().unwrap();
    let mut boot = mat_session.boot_config().clone();
    boot.expansion_device = ExpansionDevice::None;
    mat_session.set_boot_config(boot);
    mat_session.load_state(&saved_with_mat).unwrap();
    assert!(
        !mat_session.expansion_matches_config(),
        "None must detect a Family Trainer restored from save state"
    );
}


static STEREO_DURING_LOAD_ENABLE: AtomicBool = AtomicBool::new(false);

unsafe extern "C" fn env_stereo_during_load(command: u32, data: *mut c_void) -> bool {
    match command {
        RETRO_ENVIRONMENT_SET_INPUT_DESCRIPTORS => {
            // Simulate frontend enabling stereo and triggering the display callback
            // during retro_load_game (while CORE is held).
            STEREO_DURING_LOAD_ENABLE.store(true, Ordering::Release);
            if let Some(cb) = *DISPLAY_CALLBACK.lock().unwrap() {
                let _ = unsafe { cb() };
            }
            true
        }
        RETRO_ENVIRONMENT_GET_VARIABLE => {
            if data.is_null() {
                return false;
            }
            let var = unsafe { &mut *data.cast::<retro_variable>() };
            if !var.key.is_null()
                && unsafe { CStr::from_ptr(var.key) } == c"yukines_audio_stereo"
            {
                var.value = if STEREO_DURING_LOAD_ENABLE.load(Ordering::Acquire) {
                    c"enabled".as_ptr()
                } else {
                    c"disabled".as_ptr()
                };
                return true;
            }
            false
        }
        _ => unsafe { env_display_frontend(command, data) },
    }
}

#[test]
fn overclock_preserves_apu_irq_dmc_epsm_timers_and_deferred_stereo_survives_load() {
    use yukines_core::Emulator;

    // 1. $4015 frame-IRQ ack, DMC DMA start, and EPSM timer IRQ all work inside overclock scanlines.
    let mut epsm_rom = build(Spec {
        prg_banks16k: 2,
        nes2: true,
        ..Default::default()
    });
    epsm_rom[7] = (epsm_rom[7] & !0x03) | 0x03;
    epsm_rom[13] = 0x04;
    let mut emu = Emulator::new();
    emu.load_rom_from_bytes(&epsm_rom, "epsm_full_oc.nes")
        .unwrap();
    emu.bus_mut().ppu.overclock_extra_lines = 100;
    emu.bus_mut().ppu.scanline = 265;
    assert!(emu.bus().ppu.is_overclock_scanline());

    // $4015 read acknowledges pending frame IRQ on PUT cycle.
    emu.bus_mut().apu.frame_irq = true;
    emu.bus_mut().apu.put_cycle = false;
    let status = emu.bus_mut().cpu_read(0x4015, 0);
    assert_ne!(0, status & 0x40);
    emu.bus_mut().tick_apu(); // GET
    emu.bus_mut().tick_apu(); // PUT -> clears frame_irq
    assert!(
        !emu.bus().apu.frame_irq,
        "$4015 frame IRQ ack must complete on PUT cycle during overclock"
    );

    // Writing $4015 bit 4 starts DMC and arms DMC DMA within a few CPU cycles.
    emu.bus_mut().cpu_write(0x4013, 1, 0);
    emu.bus_mut().cpu_write(0x4015, 0x10, 0);
    for _ in 0..8 {
        emu.bus_mut().tick_apu();
    }
    assert!(
        emu.bus().apu.dmc_dma_running,
        "DMC DMA countdown must fire during overclock scanlines"
    );

    // EPSM Timer A (max reload = 1023 -> 1 tick to overflow) must fire IRQ during overclock.
    emu.bus_mut().cpu_write(0x401C, 0x24, 0);
    emu.bus_mut().cpu_write(0x401D, 0xFF, 0);
    emu.bus_mut().cpu_write(0x401C, 0x25, 0);
    emu.bus_mut().cpu_write(0x401D, 0x03, 0);
    emu.bus_mut().cpu_write(0x401C, 0x27, 0);
    emu.bus_mut().cpu_write(0x401D, 0x15, 0); // load + enable + reset Timer A
    let mut fired = false;
    for _ in 0..2000 {
        emu.bus_mut().tick_apu();
        if emu.bus().irq_line() {
            fired = true;
            break;
        }
    }
    assert!(fired, "EPSM Timer A IRQ must still expire during overclock scanlines");
    assert_eq!(
        0,
        emu.bus().apu.available(),
        "no audio samples may be emitted during overclock scanlines"
    );

    // 2. Stereo enabled + display callback during retro_load_game must stay visible before retro_run.
    let _guard = TestSessionGuard::acquire();
    DISPLAY_STATES.lock().unwrap().clear();
    *DISPLAY_CALLBACK.lock().unwrap() = None;
    STEREO_DURING_LOAD_ENABLE.store(false, Ordering::Relaxed);

    retro_set_environment(Some(env_stereo_during_load));
    retro_set_video_refresh(Some(video));
    retro_set_audio_sample_batch(Some(audio_batch));
    retro_set_input_poll(Some(input_poll));
    retro_set_input_state(Some(input_state));
    retro_init();

    let std_rom = build(Spec {
        prg_banks16k: 2,
        ..Default::default()
    });
    let info = retro_game_info {
        path: c"stereo_during_load.nes".as_ptr(),
        data: std_rom.as_ptr().cast(),
        size: std_rom.len(),
        meta: std::ptr::null(),
    };
    assert!(retro_load_game(&info));
    assert_eq!(
        DISPLAY_STATES.lock().unwrap().get("yukines_stereo_delay_ms"),
        Some(&true),
        "deferred stereo update during load must not be overwritten before first frame"
    );
    retro_unload_game();
}

#[test]
fn smd172b_serialize_buffer_survives_flash_growth_and_rollback() {
    let _guard = TestSessionGuard::acquire();
    retro_set_environment(Some(environment));
    retro_init();
    let mut rom = build(Spec {
        mapper: 446,
        submapper: 2,
        prg_banks16k: 32,
        chr_banks8k: 0,
        ..Default::default()
    });
    // Run in the fixed last bank and dirty six pages, exceeding normal state headroom.
    let mut code = Vec::new();
    for page in 0..6u16 {
        for (addr, value) in [
            (0x8aaa, 0xaa),
            (0x8555, 0x55),
            (0x8aaa, 0xa0),
            (0x8020 + page * 0x1000, 0x5a),
        ] {
            code.extend([0xa9, value, 0x8d, addr as u8, (addr >> 8) as u8]);
        }
    }
    code.extend([0xad, 0x20, 0xd0, 0x85, 0x10]);
    code.extend([0x4c, code.len() as u8, 0xe0]);
    let end = rom.len();
    rom[end - 8192..end - 8192 + code.len()].copy_from_slice(&code);
    rom[end - 4..end - 2].copy_from_slice(&[0, 0xe0]);
    let info = retro_game_info {
        path: c"flash446.nes".as_ptr(),
        data: rom.as_ptr().cast(),
        size: rom.len(),
        meta: std::ptr::null(),
    };
    assert!(retro_load_game(&info));
    let size = retro_serialize_size();
    let mut before = vec![0u8; size];
    assert!(retro_serialize(before.as_mut_ptr().cast(), size));
    retro_run();
    let ram = retro_get_memory_data(RETRO_MEMORY_SYSTEM_RAM).cast::<u8>();
    assert!(!ram.is_null());
    assert_eq!(unsafe { *ram.add(16) }, 0x5a);
    assert_eq!(retro_serialize_size(), size);
    let mut after = vec![0u8; size];
    assert!(retro_serialize(after.as_mut_ptr().cast(), size));
    assert!(retro_unserialize(before.as_ptr().cast(), size));
    assert!(retro_unserialize(after.as_ptr().cast(), size));
}

#[test]
fn coolgirl_flash_keeps_frontend_memory_stable_and_reloads() {
    let _guard = TestSessionGuard::acquire();
    retro_set_environment(Some(environment));
    retro_init();
    let mut rom = build(Spec {
        mapper: 342,
        prg_banks16k: 2,
        chr_banks8k: 0,
        battery: true,
        prg_ram_byte10: 0x90,
        ..Default::default()
    });
    // Copy the Flash routine into $0200 before remapping the PRG window.
    let mut routine = Vec::new();
    for (a, v) in [
        (0x5007u16, 4),
        (0x5000, 255),
        (0x5001, 254),
        (0x8aaa, 170),
        (0x8555, 85),
        (0x8aaa, 160),
        (0x8020, 0x5a),
    ] {
        if a == 0x8aaa && routine.len() == 15 {
            // Remember the value before programming, for the next power cycle.
            routine.extend([0xad, 0x20, 0x80, 0x85, 0x10]);
        }
        routine.extend([0xa9, v, 0x8d, a as u8, (a >> 8) as u8]);
    }
    routine.extend([0x4c, routine.len() as u8, 2]);
    let boot = [
        0xa2,
        routine.len() as u8 - 1,
        0xbd,
        0,
        0x81,
        0x9d,
        0,
        2,
        0xca,
        0x10,
        0xf7,
        0x4c,
        0,
        2,
    ];
    rom[16..16 + boot.len()].copy_from_slice(&boot);
    rom[272..272 + routine.len()].copy_from_slice(&routine);
    rom[16 + 32768 - 4..16 + 32768 - 2].copy_from_slice(&[0, 128]);
    let info = retro_game_info {
        path: c"coolgirl.nes".as_ptr(),
        data: rom.as_ptr().cast(),
        size: rom.len(),
        meta: std::ptr::null(),
    };
    assert!(retro_load_game(&info));
    let size = retro_get_memory_size(RETRO_MEMORY_SAVE_RAM);
    let ptr = retro_get_memory_data(RETRO_MEMORY_SAVE_RAM).cast::<u8>();
    assert!(!ptr.is_null());
    let mut initial = vec![0u8; retro_serialize_size()];
    assert!(retro_serialize(initial.as_mut_ptr().cast(), initial.len()));
    let blank = unsafe { std::slice::from_raw_parts(ptr, size) }.to_vec();
    let mut state = vec![0u8; retro_serialize_size()];
    retro_run();
    assert_eq!(size, retro_get_memory_size(RETRO_MEMORY_SAVE_RAM));
    assert_eq!(ptr, retro_get_memory_data(RETRO_MEMORY_SAVE_RAM).cast());
    assert!(retro_serialize(state.as_mut_ptr().cast(), state.len()));
    let ram = retro_get_memory_data(RETRO_MEMORY_SYSTEM_RAM).cast::<u8>();
    assert!(!ram.is_null());
    assert_eq!(unsafe { *ram.add(16) }, 0xff);
    let mut save = unsafe { std::slice::from_raw_parts(ptr, size) }.to_vec();

    // The last byte of the sector is inside the live prefix, well beyond
    // the original image. A frontend edit must precede even an immediate
    // serialize, with no intervening emulated frame.
    let mut r = yukines_core::savestate::StateReader::new(&save);
    assert_eq!(r.read_u32().unwrap(), yukines_core::rom::SAV_MAGIC);
    assert_eq!(r.read_i32().unwrap(), 3);
    r.read_sized_bytes().unwrap();
    r.read_sized_bytes().unwrap();
    assert_eq!(r.read_sized_bytes().unwrap().len(), 1 + 128 * 1024);
    let last = r.position() - 1;
    unsafe { *ptr.add(last) ^= 0x80 };
    let mut edited = vec![0; state.len()];
    assert!(retro_serialize(edited.as_mut_ptr().cast(), edited.len()));
    assert!(edited != state);
    assert!(retro_unserialize(edited.as_ptr().cast(), edited.len()));
    save[last] ^= 0x80;
    assert_eq!(ptr, retro_get_memory_data(RETRO_MEMORY_SAVE_RAM).cast());
    assert!(unsafe { std::slice::from_raw_parts(ptr, size) } == save);
    save[last] ^= 0x80;

    // Roll back across both expansion and erasure. The unused portion
    // must be zeroed and the frontend pointer must remain stable.
    for (snapshot, expected) in [(&initial, &blank), (&state, &save)] {
        assert!(retro_unserialize(snapshot.as_ptr().cast(), snapshot.len()));
        assert_eq!(size, retro_get_memory_size(RETRO_MEMORY_SAVE_RAM));
        assert_eq!(ptr, retro_get_memory_data(RETRO_MEMORY_SAVE_RAM).cast());
        assert!(unsafe { std::slice::from_raw_parts(ptr, size) } == expected.as_slice());
    }
    retro_run();
    assert!(unsafe { std::slice::from_raw_parts(ptr, size) } == save);
    retro_unload_game();
    assert!(retro_load_game(&info));
    assert_eq!(size, retro_get_memory_size(RETRO_MEMORY_SAVE_RAM));
    let dest = retro_get_memory_data(RETRO_MEMORY_SAVE_RAM).cast::<u8>();
    assert!(!dest.is_null());
    unsafe {
        std::ptr::copy_nonoverlapping(save.as_ptr(), dest, size);
    }
    retro_run();
    let ram = retro_get_memory_data(RETRO_MEMORY_SYSTEM_RAM).cast::<u8>();
    assert!(!ram.is_null());
    assert_eq!(unsafe { *ram.add(16) }, 0x5a);
}

unsafe extern "C" fn keyboard_a(port: u32, device: u32, index: u32, id: u32) -> i16 {
    i16::from((port, device, index, id) == (0, RETRO_DEVICE_KEYBOARD, 0, 97))
}

#[test]
fn pc95_keyboard_reaches_the_cpu_with_legacy_pad_headers() {
    let _guard = TestSessionGuard::acquire();
    retro_set_environment(Some(environment));
    retro_set_video_refresh(Some(video));
    retro_set_audio_sample_batch(Some(audio_batch));
    retro_set_input_poll(Some(input_poll));
    retro_set_input_state(Some(keyboard_a));
    retro_init();
    for mapper in [365, 531] {
        let mut rom = build(Spec {
            mapper,
            prg_banks16k: 2,
            chr_banks8k: 0,
            ..Default::default()
        });
        rom[15] = 1;
        // Read row 5 into zero page. A pulls column 5 low.
        let code = [
            0xa9, 5, 0x8d, 4, 0x49, 0xad, 6, 0x49, 0x85, 0x12, 0x4c, 0, 0xe0,
        ];
        let start = 16 + 0x6000;
        rom[start..start + code.len()].copy_from_slice(&code);
        rom[16 + 0x7ffc..16 + 0x7ffe].copy_from_slice(&[0, 0xe0]);
        let info = retro_game_info {
            path: c"pc95.nes".as_ptr(),
            data: rom.as_ptr().cast(),
            size: rom.len(),
            meta: std::ptr::null(),
        };
        assert!(retro_load_game(&info));
        retro_run();
        let ram = retro_get_memory_data(RETRO_MEMORY_SYSTEM_RAM).cast::<u8>();
        assert!(!ram.is_null());
        assert_eq!(unsafe { *ram.add(0x12) }, 0xdf, "mapper {mapper}");
        retro_unload_game();
    }
}

#[test]
fn um6578_keyboard_polls_retro_keys_and_exposes_full_work_ram() {
    let _guard = TestSessionGuard::acquire();
    retro_set_environment(Some(environment));
    retro_set_video_refresh(Some(video));
    retro_set_audio_sample_batch(Some(audio_batch));
    retro_set_input_poll(Some(input_poll));
    retro_set_input_state(Some(keyboard_a));
    retro_init();
    let mut rom = build(Spec {
        mapper: 405,
        nes2: true,
        prg_banks16k: 2,
        chr_banks8k: 0,
        ..Default::default()
    });
    rom[15] = 0x41;
    // Enable keyboard IRQ, poll its status and put the scan code in the top RAM byte.
    let code = [
        0xa9, 0xdf, 0x8d, 0x32, 0x40, 0xad, 0x33, 0x40, 0x29, 0x20, 0xf0, 0xf9, 0xad, 0x20,
        0x40, 0x8d, 0xff, 0x1f, 0x4c, 0x12, 0x80,
    ];
    rom[16..16 + code.len()].copy_from_slice(&code);
    rom[16 + 32764..16 + 32766].copy_from_slice(&[0, 0x80]);
    let info = retro_game_info {
        path: c"ps2.nes".as_ptr(),
        data: rom.as_ptr().cast(),
        size: rom.len(),
        meta: std::ptr::null(),
    };
    assert!(retro_load_game(&info));
    retro_run();
    assert_eq!(retro_get_memory_size(RETRO_MEMORY_SYSTEM_RAM), 8192);
    let ram = retro_get_memory_data(RETRO_MEMORY_SYSTEM_RAM).cast::<u8>();
    assert!(!ram.is_null());
    assert_eq!(unsafe { *ram.add(0x1fff) }, 0x1c);
    retro_unload_game();
}

#[test]
fn sb2000_libretro_disk_boot_change_and_resume() {
    let _guard = TestSessionGuard::acquire();
    let dir = yukines_tests::TempDirGuard::new("sb2000");
    let dir_c = CString::new(dir.path().to_string_lossy().as_ref()).unwrap();
    FDS_SYS_DIR.store(dir_c.as_ptr().cast_mut(), Ordering::Relaxed);
    let mut bios = vec![0; 524288];
    // Unlock the enhanced ports, then check motor B and the change signal.
    let code = [
        0xa9, 0x65, 0xa2, 0x76, 0x8d, 0x31, 0x40, 0x8e, 0x31, 0x40, 0xad, 2, 0x42, 0x85, 0x41,
        0xad, 7, 0x42, 0x85, 0x42, 0x4c, 0x14, 0x80,
    ];
    bios[..code.len()].copy_from_slice(&code);
    bios[0x7ffc..0x7ffe].copy_from_slice(&[0, 128]);
    std::fs::write(dir.join("SB2000.BIN"), bios).unwrap();
    retro_set_environment(Some(env_auto_insert_fds));
    retro_init();
    let img = vec![0; 720 * 1024];
    let mut info = retro_game_info {
        path: c"lesson.img".as_ptr(),
        data: img.as_ptr().cast(),
        size: img.len(),
        meta: std::ptr::null(),
    };
    assert!(retro_load_game(&info));
    retro_run();
    let ram = retro_get_memory_data(RETRO_MEMORY_SYSTEM_RAM).cast::<u8>();
    assert!(!ram.is_null());
    assert_eq!(unsafe { *ram.add(0x41) }, 0x25);
    assert_eq!(unsafe { *ram.add(0x42) }, 128);
    let disk = FDS_DISK_INTERFACE.load(Ordering::Relaxed);
    assert!(!disk.is_null());
    let disk = unsafe { &*disk };
    let eject = disk.set_eject_state.unwrap();
    let replace = disk.replace_image_index.unwrap();
    let mut state = vec![0; retro_serialize_size()];
    assert_eq!(unsafe { disk.get_num_images.unwrap()() }, 1);
    assert!(unsafe { eject(true) });
    let replacement = vec![0; 1440 * 1024];
    info.data = replacement.as_ptr().cast();
    info.size = replacement.len();
    assert!(unsafe { replace(0, &info) });
    assert!(unsafe { eject(false) });
    assert!(retro_serialize(state.as_mut_ptr().cast(), state.len()));
    assert!(unsafe { eject(true) });
    assert!(retro_unserialize(state.as_ptr().cast(), state.len()));
    assert!(!unsafe { disk.get_eject_state.unwrap()() });
    retro_unload_game();
    FDS_SYS_DIR.store(std::ptr::null_mut(), Ordering::Relaxed);
    FDS_DISK_INTERFACE.store(std::ptr::null_mut(), Ordering::Relaxed);
}

#[test]
fn unrom512_and_rainbow_publish_flash_before_writes_and_rollback_the_frontend_buffer() {
    let _guard = TestSessionGuard::acquire();
    retro_set_environment(Some(environment));
    retro_init();
    for mapper in [30, 682] {
        let mut rom = build(Spec {
            mapper,
            prg_banks16k: 2,
            chr_banks8k: usize::from(mapper == 682),
            battery: true,
            prg_ram_byte10: if mapper == 682 { 0x90 } else { 0 },
            ..Default::default()
        });
        // Record the original byte, program it from the fixed page, then
        // record readback. The first byte identifies a successful reload.
        let mut code = vec![0xad, 0x20, 0x80, 0x85, 0x10];
        let writes: &[(u16, u8)] = if mapper == 30 {
            &[
                (0xc000, 1),
                (0x9555, 0xaa),
                (0xc000, 0),
                (0xaaaa, 0x55),
                (0xc000, 1),
                (0x9555, 0xa0),
                (0xc000, 0),
                (0x8020, 0x5a),
            ]
        } else {
            &[
                (0x8aaa, 0xaa),
                (0x8555, 0x55),
                (0x8aaa, 0xa0),
                (0x8020, 0x5a),
            ]
        };
        for &(addr, data) in writes {
            code.extend([0xa9, data, 0x8d, addr as u8, (addr >> 8) as u8]);
        }
        code.extend([0xad, 0x20, 0x80, 0x85, 0x11]);
        code.extend([0x4c, code.len() as u8, 0xe0]);
        rom[16 + 0x20] = 0xff;
        rom[16 + 0x6000..16 + 0x6000 + code.len()].copy_from_slice(&code);
        rom[16 + 0x7ffc..16 + 0x7ffe].copy_from_slice(&[0, 0xe0]);
        let info = retro_game_info {
            path: c"program.nes".as_ptr(),
            data: rom.as_ptr().cast(),
            size: rom.len(),
            meta: std::ptr::null(),
        };
        assert!(retro_load_game(&info));
        let size = retro_get_memory_size(RETRO_MEMORY_SAVE_RAM);
        let ram = || retro_get_memory_data(RETRO_MEMORY_SAVE_RAM).cast::<u8>();
        let ptr = ram();
        assert!(!ptr.is_null() && size > 32768, "mapper {mapper}");
        let snapshot = || {
            assert_eq!(size, retro_get_memory_size(RETRO_MEMORY_SAVE_RAM));
            assert_eq!(ptr, ram());
            unsafe { std::slice::from_raw_parts(ptr, size) }.to_vec()
        };
        let clean = snapshot();
        let mut state = vec![0u8; retro_serialize_size()];
        assert!(retro_serialize(state.as_mut_ptr().cast(), state.len()));
        retro_run();
        let result = || {
            let memory = retro_get_memory_data(RETRO_MEMORY_SYSTEM_RAM).cast::<u8>();
            assert!(!memory.is_null());
            unsafe { [*memory.add(16), *memory.add(17)] }
        };
        assert_eq!(result(), [0xff, 0x5a], "mapper {mapper}");
        let dirty = snapshot();
        assert_ne!(clean, dirty);
        let mut programmed = vec![0u8; state.len()];
        assert!(retro_serialize(
            programmed.as_mut_ptr().cast(),
            programmed.len()
        ));
        assert!(retro_unserialize(state.as_ptr().cast(), state.len()));
        assert_eq!(snapshot(), clean);
        assert!(retro_unserialize(
            programmed.as_ptr().cast(),
            programmed.len()
        ));
        assert_eq!(snapshot(), dirty);
        retro_reset();
        assert_eq!(snapshot(), dirty);
        retro_unload_game();
        assert!(retro_load_game(&info));
        assert_eq!(size, retro_get_memory_size(RETRO_MEMORY_SAVE_RAM));
        let dest = ram();
        assert!(!dest.is_null());
        unsafe {
            std::ptr::copy_nonoverlapping(dirty.as_ptr(), dest, size);
        }
        retro_run();
        assert_eq!(result(), [0x5a, 0x5a], "mapper {mapper}");
        retro_unload_game();
    }
}

#[test]
fn vs_dual_overscan_crops_each_monitor_before_composing_video() {
    use yukines_desktop::video_frame::RgbaFrame;
    use yukines_desktop::video_layout::FrameCrop;

    let _guard = TestSessionGuard::acquire();
    let mut rom = build(Spec {
        mapper: 99,
        prg_banks16k: 4,
        chr_banks8k: 4,
        ..Default::default()
    });
    rom[7] |= 1;
    rom[13] = 0x50;
    rom[15] = 4;
    let (prg, chr) = rom[16..].split_at_mut(65536);
    for (side, bank) in prg.chunks_exact_mut(32768).enumerate() {
        let mut code = vec![0x78, 0xa2, 2, 0x2c, 2, 0x20, 0x10, 0xfb, 0xca, 0xd0, 0xf8];
        let mut put = |reg, val| code.extend_from_slice(&[0xa9, val, 0x8d, reg, 0x20]);
        // Give each screen a different background and put a bright tile
        // at x=8, y=8, the first pixel visible after the per-screen crop.
        put(6, 0x3f);
        put(6, 0);
        put(7, if side == 0 { 0x0f } else { 0x16 });
        put(7, 0x30);
        put(6, 0x20);
        put(6, 0x21);
        put(7, 1);
        put(6, 0x20);
        put(6, 0);
        put(5, 0);
        put(5, 0);
        put(1, 0x0a);
        code.extend_from_slice(&[0x4c, code.len() as u8, 0x80]);
        bank[..code.len()].copy_from_slice(&code);
        bank[0x7ffc..0x7ffe].copy_from_slice(&[0, 0x80]);
    }
    for bank in chr.chunks_exact_mut(8192) {
        bank.fill(0);
        bank[16..24].fill(0xff);
    }

    VT_GEOMETRY.lock().unwrap().clear();
    VT_VIDEO_PIXELS.lock().unwrap().clear();
    CALLBACK_ERRORS.store(0, Ordering::Relaxed);
    LAST_WIDTH.store(480, Ordering::Relaxed);
    retro_set_environment(Some(vt_environment));
    retro_set_video_refresh(Some(vt_video));
    retro_init();
    let info = retro_game_info {
        path: c"vs-dual.nes".as_ptr(),
        data: rom.as_ptr().cast(),
        size: rom.len(),
        meta: std::ptr::null(),
    };
    assert!(retro_load_game(&info));
    let mut host = yukines_bridge::HostSession::new();
    host.load_bytes(&rom, "vs-dual.nes").unwrap();
    assert!(host.is_vs_dual());
    let mut av = retro_system_av_info::default();
    retro_get_system_av_info(&mut av);
    assert_eq!(
        (av.geometry.base_width, av.geometry.base_height),
        (480, 224)
    );
    assert!((av.geometry.aspect_ratio - 8.0 / 3.0).abs() < 0.001);
    for _ in 0..6 {
        host.step_frame().unwrap();
        retro_run();
    }
    let native = host.frame_view().unwrap();
    let y8 = &native.pixels[8 * 512..9 * 512];
    assert_ne!(y8[8], y8[16], "left edge pattern");
    assert_ne!(y8[264], y8[272], "right edge pattern");
    assert_ne!(y8[16], y8[272], "distinct backgrounds");
    assert_eq!(LAST_PITCH.load(Ordering::Relaxed), 480 * 4);
    let video = VT_VIDEO_PIXELS.lock().unwrap();
    assert_eq!(video.len(), 480 * 224);
    for (i, row) in video.chunks_exact(480).enumerate() {
        let start = (i + 8) * 512 + 8;
        assert_eq!(&row[..240], &native.pixels[start..start + 240]);
        assert_eq!(&row[240..], &native.pixels[start + 256..start + 496]);
    }
    drop(video);
    let rgba = RgbaFrame::from(native);
    let crop = FrameCrop::from_overscan(rgba.size, [8, 4, 7, 9]);
    let out = rgba.crop_vs_dual(crop).unwrap();
    assert_eq!(out.size, (480, 228));
    for (i, row) in out.pixels.chunks_exact(480 * 4).enumerate() {
        let start = ((i + 8) * 512 + 7) * 4;
        assert_eq!(&row[..960], &rgba.pixels[start..start + 960]);
        assert_eq!(&row[960..], &rgba.pixels[start + 1024..start + 1984]);
    }
    let full = rgba
        .crop_vs_dual(FrameCrop::from_overscan(rgba.size, [0; 4]))
        .unwrap();
    assert!(std::sync::Arc::ptr_eq(&full.pixels, &rgba.pixels));
    assert_eq!(CALLBACK_ERRORS.load(Ordering::Relaxed), 0);
    retro_unload_game();
}

unsafe extern "C" fn yuxing_input(port: u32, device: u32, index: u32, id: u32) -> i16 {
    match (port, device, index, id) {
        (0, RETRO_DEVICE_MOUSE, 0, 0) => 23,
        (0, RETRO_DEVICE_MOUSE, 0, 2) | (0, RETRO_DEVICE_KEYBOARD, 0, 97) => 1,
        _ => 0,
    }
}

fn yuxing_firmware() -> Vec<u8> {
    let mut rom = build(Spec {
        mapper: 169,
        prg_banks16k: 2,
        chr_banks8k: 0,
        ..Default::default()
    });
    rom[15] = 0x43;
    let mut code = vec![
        // Select keyboard row 0 and the mouse activity line on OUT2.
        0xa9, 1, 0x8d, 2, 0x42, 0xad, 7, 0x42, 0x85, 0x40,
        0xa9, 4, 0x8d, 0x16, 0x40, 0xad, 0x16, 0x40, 0x29, 1, 0x85, 0x41,
    ];
    // Sense drive status, read the first byte, write a marker. Reset the
    // controller between requests to end each short transfer.
    for (dest, bytes) in [
        (0x42, &[4, 0][..]),
        (0x43, &[0x46, 0, 0, 0, 1, 2, 1, 27, 0xff]),
        (0, &[0x45, 0, 0, 0, 1, 2, 1, 27, 0xff, 0xa6]),
    ] {
        code.extend([0xa9, 0, 0x8d, 1, 0x43, 0xa9, 0x14, 0x8d, 1, 0x43]);
        for &byte in bytes {
            code.extend([0xa9, byte, 0x8d, 5, 0x42]);
        }
        if dest != 0 {
            code.extend([0xad, 5, 0x43, 0x85, dest]);
        }
    }
    code.extend([0x4c, code.len() as u8, 0x80]);
    rom[16..16 + code.len()].copy_from_slice(&code);
    rom[16 + 32764..16 + 32766].copy_from_slice(&[0, 0x80]);
    rom
}

#[test]
fn bung_mfc_reserves_room_for_an_inserted_floppy_before_loading_media() {
    let rom = build(Spec { mapper: 761, chr_banks8k: 0, ..Spec::default() });
    check_drive_a_state(c"mfc.nes", &rom, c"Bung MFC A: [1] test.img");
}

#[test]
#[ignore = "requires the original learning computer ZIPs"]
fn batong_firmware_and_system_card_share_drive_a_and_restore_the_disk() {
    let dir = std::path::PathBuf::from(
        std::env::var_os("YUKINES_LEARNING_ROMS").expect("set YUKINES_LEARNING_ROMS"),
    );
    for stem in ["[BIOS] Batong BT-686", "Batong BT-686 Card (System V2.0)"] {
        let rom = yukines_core::rom::loader::read_rom_bytes(&dir.join(format!("{stem}.zip"))).unwrap();
        let path = dir.join(format!("{stem}.nes"));
        let path = CString::new(path.to_str().unwrap()).unwrap();
        check_drive_a_state(&path, &rom, c"Batong BT-686 A: [1] test.img");
    }
}

fn check_drive_a_state(path: &CStr, rom: &[u8], expected: &CStr) {
    let _guard = TestSessionGuard::acquire();
    retro_set_environment(Some(env_auto_insert_fds));
    retro_init();
    let mut info = retro_game_info {
        path: path.as_ptr(),
        data: rom.as_ptr().cast(),
        size: rom.len(),
        meta: std::ptr::null(),
    };
    assert!(retro_load_game(&info));
    let disk = FDS_DISK_INTERFACE.load(Ordering::Relaxed);
    assert!(!disk.is_null());
    let disk = unsafe { &*disk };
    let mut state = vec![0; retro_serialize_size()];
    let image = vec![0x59; 2880 * 1024];
    info.path = c"test.img".as_ptr();
    info.data = image.as_ptr().cast();
    info.size = image.len();
    assert!(unsafe { disk.set_eject_state.unwrap()(true) });
    assert!(unsafe { disk.add_image_index.unwrap()() });
    assert!(unsafe { disk.replace_image_index.unwrap()(0, &info) });
    assert!(unsafe { disk.set_image_index.unwrap()(0) });
    assert!(unsafe { disk.set_eject_state.unwrap()(false) });
    let mut label = [0i8; 64];
    assert!(unsafe { disk.get_image_label.unwrap()(0, label.as_mut_ptr(), label.len()) });
    assert_eq!(unsafe { CStr::from_ptr(label.as_ptr()) }, expected);
    assert_eq!(retro_serialize_size(), state.len());
    assert!(retro_serialize(state.as_mut_ptr().cast(), state.len()));
    assert!(unsafe { disk.set_eject_state.unwrap()(true) });
    assert!(retro_unserialize(state.as_ptr().cast(), state.len()));
    assert!(!unsafe { disk.get_eject_state.unwrap()() });
    retro_unload_game();
    retro_deinit();
}

#[test]
fn yuxing_keyboard_mouse_empty_drive_append_swap_and_state_size() {
    let _guard = TestSessionGuard::acquire();
    retro_set_environment(Some(env_auto_insert_fds));
    retro_set_input_state(Some(yuxing_input));
    retro_init();
    let rom = yuxing_firmware();
    let mut info = retro_game_info {
        path: c"yx.nes".as_ptr(),
        data: rom.as_ptr().cast(),
        size: rom.len(),
        meta: std::ptr::null(),
    };
    assert!(retro_load_game(&info));
    let disk = FDS_DISK_INTERFACE.load(Ordering::Relaxed);
    assert!(!disk.is_null());
    let disk = unsafe { &*disk };
    let eject = disk.set_eject_state.unwrap();
    let append = disk.add_image_index.unwrap();
    let select = disk.set_image_index.unwrap();
    let replace = disk.replace_image_index.unwrap();
    let count = disk.get_num_images.unwrap();
    let label = disk.get_image_label.unwrap();
    {
        let states = DISPLAY_STATES.lock().unwrap();
        assert_eq!(states.get("yukines_floppy_boot"), Some(&true));
        assert_eq!(states.get("yukines_floppy_write_protect"), Some(&true));
    }
    assert_eq!(unsafe { count() }, 0);
    assert!(unsafe { disk.get_eject_state.unwrap()() });
    assert!(unsafe { eject(false) });
    assert!(!unsafe { disk.get_eject_state.unwrap()() });
    assert!(!unsafe { append() });
    assert!(unsafe { eject(true) });
    let mut state = vec![0; retro_serialize_size()];
    let mut buf = [0i8; 64];
    let boot = |value| {
        retro_reset();
        retro_run();
        let ram = retro_get_memory_data(RETRO_MEMORY_SYSTEM_RAM).cast::<u8>();
        assert!(!ram.is_null());
        let observed = unsafe { std::slice::from_raw_parts(ram.add(0x40), 4) };
        assert_eq!(observed, &[0x10, 1, 0x38, value]);
    };
    for (index, size, first) in [(0, 1440, 0x5a), (1, 2880, 0x39)] {
        let image = vec![first; size * 1024];
        info.path = c"disks/work.img".as_ptr();
        info.data = image.as_ptr().cast();
        info.size = image.len();
        assert!(unsafe { append() });
        assert_eq!(unsafe { count() }, index + 1);
        assert!(unsafe { replace(index, &info) });
        assert!(unsafe { select(index) });
        assert!(unsafe { label(index, buf.as_mut_ptr(), buf.len()) });
        let labels = [c"Yuxing A: [1] work.img", c"Yuxing A: [2] work.img"];
        assert_eq!(unsafe { CStr::from_ptr(buf.as_ptr()) }, labels[index as usize]);
        assert!(unsafe { disk.get_image_path.unwrap()(index, buf.as_mut_ptr(), buf.len()) });
        assert_eq!(unsafe { CStr::from_ptr(buf.as_ptr()) }, c"disks/work.img");
        assert!(unsafe { eject(false) });
        assert!(!unsafe { replace(index, &info) });
        assert!(!unsafe { select(index) });
        boot(first);
        assert_eq!(image[0], first);
        assert_eq!(retro_serialize_size(), state.len());
        assert!(retro_serialize(state.as_mut_ptr().cast(), state.len()));
        assert!(unsafe { eject(true) });
    }
    assert!(unsafe { select(0) });
    assert!(unsafe { eject(false) });
    boot(0xa6);
    assert!(retro_unserialize(state.as_ptr().cast(), state.len()));
    assert!(!unsafe { disk.get_eject_state.unwrap()() });
    assert_eq!(unsafe { disk.get_image_index.unwrap()() }, 1);
    assert!(unsafe { eject(true) });
    assert!(unsafe { replace(0, std::ptr::null()) });
    assert_eq!(unsafe { count() }, 1);
    assert_eq!(unsafe { disk.get_image_index.unwrap()() }, 0);
    assert!(unsafe { replace(0, std::ptr::null()) });
    assert_eq!(unsafe { count() }, 0);
    // Loading the removed disk from a state must leave the new disk and
    // its in-memory edits accessible, even without an intervening eject.
    let dir = yukines_tests::TempDirGuard::new("yuxing-swap");
    let file = dir.join("new.img");
    let path = CString::new(file.to_string_lossy().as_ref()).unwrap();
    info.path = path.as_ptr();
    info.data = std::ptr::null();
    info.size = 0;
    std::fs::write(&file, vec![0u8; 2880 * 1024 + 1]).unwrap();
    assert!(!unsafe { replace(0, &info) });
    assert_eq!(unsafe { count() }, 0);
    std::fs::write(&file, vec![0x27; 720 * 1024]).unwrap();
    assert!(unsafe { replace(0, &info) });
    assert!(unsafe { eject(false) });
    boot(0x27);
    for _ in 0..2 {
        assert!(retro_unserialize(state.as_ptr().cast(), state.len()));
        assert_eq!(unsafe { count() }, 2);
        assert_eq!(unsafe { disk.get_image_index.unwrap()() }, 1);
        assert!(!unsafe { disk.get_image_path.unwrap()(1, buf.as_mut_ptr(), buf.len()) });
        assert!(unsafe { label(1, buf.as_mut_ptr(), buf.len()) });
        assert_eq!(unsafe { CStr::from_ptr(buf.as_ptr()) }, c"Yuxing A: [2] (state)");
    }
    assert!(unsafe { eject(true) });
    assert!(unsafe { select(0) });
    assert!(unsafe { eject(false) });
    boot(0xa6);
    assert_eq!(std::fs::read(file).unwrap()[0], 0x27);
    retro_unload_game();
    FDS_DISK_INTERFACE.store(std::ptr::null_mut(), Ordering::Relaxed);
}

unsafe extern "C" fn env_yuxing_disk(command: u32, data: *mut c_void) -> bool {
    if command == RETRO_ENVIRONMENT_GET_VARIABLE && !data.is_null() {
        let var = unsafe { &mut *data.cast::<retro_variable>() };
        if !var.key.is_null() && unsafe { CStr::from_ptr(var.key) } == c"yukines_floppy_boot" {
            var.value = c"yuxing".as_ptr();
            return true;
        }
    }
    unsafe { env_fds_with_option(command, data, c"yukines_floppy_write_protect") }
}

#[test]
fn yuxing_direct_floppy_boot_prefers_selected_firmware_and_honors_protection() {
    let _guard = TestSessionGuard::acquire();
    let dir = yukines_tests::TempDirGuard::new("yuxing");
    let dir_c = CString::new(dir.path().to_string_lossy().as_ref()).unwrap();
    FDS_SYS_DIR.store(dir_c.as_ptr().cast_mut(), Ordering::Relaxed);
    std::fs::write(dir.join("SB2000.BIN"), [0; 32]).unwrap();
    std::fs::write(dir.join("YUXING.BIN"), yuxing_firmware()).unwrap();
    retro_set_environment(Some(env_yuxing_disk));
    retro_set_input_state(Some(yuxing_input));
    retro_init();
    let image = vec![0x76u8; 1440 * 1024];
    let info = retro_game_info {
        path: c"lesson.ima".as_ptr(),
        data: image.as_ptr().cast(),
        size: image.len(),
        meta: std::ptr::null(),
    };
    assert!(retro_load_game(&info));
    for _ in 0..2 {
        retro_run();
        let ram = retro_get_memory_data(RETRO_MEMORY_SYSTEM_RAM).cast::<u8>();
        assert!(!ram.is_null());
        assert_eq!(unsafe { *ram.add(0x42) }, 0x78);
        assert_eq!(unsafe { *ram.add(0x43) }, 0x76);
        retro_reset();
    }
    retro_unload_game();
    FDS_SYS_DIR.store(std::ptr::null_mut(), Ordering::Relaxed);
    FDS_DISK_INTERFACE.store(std::ptr::null_mut(), Ordering::Relaxed);
}

#[test]
fn libretro_sprite_limit_values_preserve_legacy_unlimited_and_mask_only_in_adaptive() {
    static MODE: AtomicUsize = AtomicUsize::new(0);
    unsafe extern "C" fn options(command: u32, data: *mut c_void) -> bool {
        if command == RETRO_ENVIRONMENT_GET_VARIABLE && !data.is_null() {
            let var = unsafe { &mut *data.cast::<retro_variable>() };
            if unsafe { CStr::from_ptr(var.key) } == c"yukines_unlimited_sprites" {
                var.value = [c"disabled", c"adaptive", c"enabled"][MODE.load(Ordering::Relaxed)].as_ptr();
                return true;
            }
        }
        unsafe { environment(command, data) }
    }

    let _guard = TestSessionGuard::acquire();
    retro_set_environment(Some(options));
    LAST_WIDTH.store(256, Ordering::Relaxed);
    retro_set_video_refresh(Some(vt_video));
    retro_init();
    // Nine sprites on two rows, with a repeated X on the second row only.
    let mut rom = build(Spec::default());
    let mut code = vec![0x78, 0x2c, 2, 0x20, 0x10, 0xfb, 0x2c, 2, 0x20, 0x10, 0xfb];
    let mut write = |reg, value| code.extend([0xa9, value, 0x8d, reg, 0x20]);
    write(3, 0);
    for y in [99, 119] {
        for slot in 0..9 {
            for byte in [y, 0, 0, if y == 119 && slot == 1 { 0 } else { slot * 8 }] {
                write(4, byte);
            }
        }
    }
    write(6, 0x3f);
    write(6, 0x13);
    write(7, 0x16);
    write(1, 0x14);
    let [lo, hi] = (0x8000 + code.len() as u16).to_le_bytes();
    code.extend([0x4c, lo, hi]);
    rom[16..16 + code.len()].copy_from_slice(&code);
    rom[16 + 0x3ffc..16 + 0x3ffe].copy_from_slice(&[0, 0x80]);
    rom[16 + 0x4000..16 + 0x4010].fill(0xff);
    for (mode, ninth) in [(0, [false, false]), (1, [true, false]), (2, [true, true])] {
        MODE.store(mode, Ordering::Relaxed);
        assert!(retro_load_game(&retro_game_info {
            path: c"sprites.nes".as_ptr(),
            data: rom.as_ptr().cast(),
            size: rom.len(),
            meta: std::ptr::null(),
        }));
        for _ in 0..5 { retro_run(); }
        let pixels = VT_VIDEO_PIXELS.lock().unwrap();
        for (row, visible) in [100usize, 120].into_iter().zip(ninth) {
            let offset = row * 256;
            assert_ne!(pixels[offset + 4], pixels[offset + 200]);
            assert_eq!(pixels[offset + 4] == pixels[offset + 68], visible, "mode {mode} row {row}");
        }
        retro_unload_game();
    }
}

#[test]
fn automatic_port_two_snes_mouse_reaches_game_via_frontend_pointer() {
    let _guard = TestSessionGuard::acquire();
    retro_set_environment(Some(environment));
    retro_set_video_refresh(Some(video));
    retro_set_audio_sample_batch(Some(audio_batch));
    retro_set_input_poll(Some(input_poll));
    retro_set_input_state(Some(yuxing_input));
    retro_init();
    let mut rom = build(Spec {
        nes2: true,
        prg_banks16k: 2,
        ..Default::default()
    });
    rom[15] = 0x48;
    // Latch a report and store each D0 sample separately. Keep the CPU
    // in a loop after the first report to avoid consuming the next frame.
    let mut program = vec![0xa9, 1, 0x8d, 0x16, 0x40, 0xa9, 0, 0x8d, 0x16, 0x40];
    for byte in 0x20..0x40 {
        program.extend_from_slice(&[0xad, 0x17, 0x40, 0x29, 1, 0x85, byte]);
    }
    program.extend_from_slice(&[0x4c, program.len() as u8, 0x80]);
    rom[16..16 + program.len()].copy_from_slice(&program);
    rom[16 + 0x7ffc..16 + 0x7ffe].copy_from_slice(&[0, 0x80]);
    let info = retro_game_info {
        path: c"port2.nes".as_ptr(),
        data: rom.as_ptr().cast(),
        size: rom.len(),
        meta: std::ptr::null(),
    };
    assert!(retro_load_game(&info));
    retro_run();
    let ram = retro_get_memory_data(RETRO_MEMORY_SYSTEM_RAM).cast::<u8>();
    assert!(!ram.is_null());
    let sample = unsafe { std::slice::from_raw_parts(ram.add(0x20), 32) };
    let packet = sample.iter().fold(0u32, |acc, &bit| (acc << 1) | u32::from(bit));
    assert_eq!(packet, 0x0041_0017); // primary button, X = 23
    retro_unload_game();
}

#[test]
fn libretro_overclock_before_nmi_option_keeps_audio_pacing() {
    static AUDIO_FRAMES: AtomicUsize = AtomicUsize::new(0);
    static MODE: AtomicU32 = AtomicU32::new(0); // 0=off, 1=before+200, 2=after+200

    unsafe extern "C" fn env_oc_mode(cmd: u32, data: *mut c_void) -> bool {
        match cmd {
            RETRO_ENVIRONMENT_GET_VARIABLE => {
                if data.is_null() {
                    return false;
                }
                let var = unsafe { &mut *data.cast::<retro_variable>() };
                if var.key.is_null() {
                    return false;
                }
                let mode = MODE.load(Ordering::Relaxed);
                match unsafe { CStr::from_ptr(var.key) }.to_bytes() {
                    b"yukines_overclock_before_nmi" if mode == 1 => {
                        var.value = c"200".as_ptr();
                        true
                    }
                    b"yukines_overclock" if mode == 2 => {
                        var.value = c"200".as_ptr();
                        true
                    }
                    _ => false,
                }
            }
            _ => environment(cmd, data),
        }
    }
    unsafe extern "C" fn count_audio(_data: *const i16, frames: usize) -> usize {
        AUDIO_FRAMES.fetch_add(frames, Ordering::Relaxed);
        frames
    }

    // Synthetic NROM program:
    //   Enables rendering ($2001 = $1E) with a solid sprite 0 at (Y=8, X=8) over
    //   a solid BG tile so Sprite 0 Hit clears on pre-render and fires at line 9.
    //   After each NMI, waits for Sprite 0 Hit to clear then set (skipping VBlank
    //   and any AfterNmi lines), clears $03, runs ~30,720 cycles (> lines 9..241
    //   = ~26,370 cycles), and sets $03 = 1.
    //   NMI checks $03: if non-zero (finished BEFORE NMI arrived), increments $00
    //   (on-time count), then increments $01 (total NMIs) and sets $02.
    let mut rom = build(Spec {
        prg_banks16k: 2,
        chr_banks8k: 1,
        ..Default::default()
    });
    // Fill tile 0 and tile 1 with opaque pixels so BG + Sprite 0 collide cleanly.
    rom[16 + 0x8000..16 + 0x8000 + 32].fill(0xFF);
    let reset: &[u8] = &[
        0x78, // SEI
        0xA9, 0x00, 0x85, 0x00, 0x85, 0x01, 0x85, 0x02, 0x85, 0x03,
        // OAM[0..4] = (Y=8, tile=0, attr=0, X=8)
        0xA9, 0x00, 0x8D, 0x03, 0x20,
        0xA9, 0x08, 0x8D, 0x04, 0x20,
        0xA9, 0x00, 0x8D, 0x04, 0x20,
        0xA9, 0x00, 0x8D, 0x04, 0x20,
        0xA9, 0x08, 0x8D, 0x04, 0x20,
        // Enable BG + sprites ($1E) and NMI ($80)
        0xA9, 0x1E, 0x8D, 0x01, 0x20,
        0xA9, 0x80, 0x8D, 0x00, 0x20,
        // frame_loop: ($802E) wait for NMI flag $02 != 0
        0xA5, 0x02, 0xF0, 0xFC,
        0xA9, 0x00, 0x85, 0x02,
        // wait_s0_clear: wait until pre-render clears Sprite 0 Hit ($2002 bit 6 == 0)
        0x2C, 0x02, 0x20, 0x70, 0xFB,
        // wait_s0_set: wait until Sprite 0 Hit fires at scanline ~9 ($2002 bit 6 == 1)
        0x2C, 0x02, 0x20, 0x50, 0xFB,
        // Clear completion flag and run heavy work (~30,720 cycles > lines 9..241).
        0xA9, 0x00, 0x85, 0x03,
        0xA2, 0x18, 0xA0, 0x00,
        0x88, 0xD0, 0xFD, 0xCA, 0xD0, 0xFA,
        0xA9, 0x01, 0x85, 0x03, // finished before NMI!
        0x4C, 0x2E, 0x80, // JMP frame_loop
    ];
    let nmi: &[u8] = &[
        0xA5, 0x03, // LDA $03
        0xF0, 0x02, // BEQ missed (+2 -> skips INC $00)
        0xE6, 0x00, // INC $00 (on-time count)
        // missed:
        0xA9, 0x00, 0x85, 0x03, // STA $03 (clear)
        0xE6, 0x01, // INC $01 (NMI count)
        0xE6, 0x02, // INC $02 (wake main loop)
        0x40, // RTI
    ];
    rom[16..16 + reset.len()].copy_from_slice(reset);
    rom[16 + 0x60..16 + 0x60 + nmi.len()].copy_from_slice(nmi);
    rom[16 + 0x7FFA..16 + 0x7FFC].copy_from_slice(&[0x60, 0x80]);
    rom[16 + 0x7FFC..16 + 0x7FFE].copy_from_slice(&[0x00, 0x80]);

    let run_mode = |mode: u32| -> (u8, u8, usize) {
        let _guard = TestSessionGuard::acquire();
        MODE.store(mode, Ordering::Relaxed);
        AUDIO_FRAMES.store(0, Ordering::Relaxed);
        retro_set_environment(Some(env_oc_mode));
        retro_set_video_refresh(Some(video));
        retro_set_audio_sample_batch(Some(count_audio));
        retro_set_input_poll(Some(input_poll));
        retro_set_input_state(Some(input_state));
        retro_init();

        let info = retro_game_info {
            path: c"oc_before_nmi.nes".as_ptr(),
            data: rom.as_ptr().cast(),
            size: rom.len(),
            meta: std::ptr::null(),
        };
        assert!(retro_load_game(&info));
        for _ in 0..4 {
            retro_run();
        }
        AUDIO_FRAMES.store(0, Ordering::Relaxed);
        for _ in 0..10 {
            retro_run();
        }
        let ram = retro_get_memory_data(RETRO_MEMORY_SYSTEM_RAM).cast::<u8>();
        let on_time = unsafe { *ram };
        let nmis = unsafe { *ram.add(1) };
        let frames = AUDIO_FRAMES.load(Ordering::Relaxed);
        retro_unload_game();
        (on_time, nmis, frames)
    };

    let (off_done, off_nmis, off_audio) = run_mode(0);
    let (before_done, before_nmis, before_audio) = run_mode(1);
    let (after_done, after_nmis, after_audio) = run_mode(2);

    assert!(off_nmis >= 12 && before_nmis >= 12 && after_nmis >= 12);
    assert!(
        off_done * 2 <= off_nmis,
        "stock NTSC should slow to <= half rate: done={off_done}, nmis={off_nmis}"
    );
    assert!(
        after_done * 2 <= after_nmis,
        "AfterNmi-only should still slow to <= half rate: done={after_done}, nmis={after_nmis}"
    );
    assert!(
        before_done + 2 >= before_nmis,
        "BeforeNmi +200 must finish before NMI each frame: done={before_done}, nmis={before_nmis}"
    );
    for (label, frames) in [("off", off_audio), ("before", before_audio), ("after", after_audio)] {
        assert!(
            (7950..=8070).contains(&frames),
            "mode {label}: expected ~8008 audio frames over 10 NTSC frames, got {frames}"
        );
    }
}

#[test]
fn custom_512_color_pal_and_color_composite_options_work_and_hide_dynamically() {
    use std::collections::HashMap;
    use std::sync::atomic::AtomicI32;

    static DIR_PTR: AtomicPtr<c_char> = AtomicPtr::new(std::ptr::null_mut());
    static PALETTE: AtomicPtr<c_char> = AtomicPtr::new(c"custom".as_ptr().cast_mut());
    static SAT_VAL: AtomicI32 = AtomicI32::new(0);
    static COMP_MODE: AtomicU32 = AtomicU32::new(0); // 0=off, 1=ntsc_svideo, 2=ntsc_composite
    static VAR_DIRTY: AtomicBool = AtomicBool::new(false);
    static DISPLAY_MAP: Mutex<Option<HashMap<String, bool>>> = Mutex::new(None);
    static PIXEL: AtomicU32 = AtomicU32::new(0);

    unsafe extern "C" fn env_p1_2(command: u32, data: *mut c_void) -> bool {
        match command {
            RETRO_ENVIRONMENT_GET_SYSTEM_DIRECTORY => {
                if !data.is_null() {
                    unsafe { *data.cast::<*const c_char>() = DIR_PTR.load(Ordering::Relaxed) };
                }
                true
            }
            RETRO_ENVIRONMENT_SET_CORE_OPTIONS_DISPLAY => {
                if !data.is_null() {
                    let disp = unsafe { &*data.cast::<retro_core_option_display>() };
                    if !disp.key.is_null() {
                        let key = unsafe { CStr::from_ptr(disp.key) }.to_string_lossy().into_owned();
                        DISPLAY_MAP
                            .lock()
                            .unwrap()
                            .get_or_insert_with(HashMap::new)
                            .insert(key, disp.visible);
                    }
                }
                true
            }
            RETRO_ENVIRONMENT_GET_VARIABLE_UPDATE => {
                if !data.is_null() {
                    let dirty = VAR_DIRTY.swap(false, Ordering::AcqRel);
                    unsafe { *data.cast::<bool>() = dirty };
                }
                true
            }
            RETRO_ENVIRONMENT_GET_VARIABLE => {
                let variable = unsafe { &mut *data.cast::<retro_variable>() };
                let key = unsafe { CStr::from_ptr(variable.key) };
                variable.value = match key.to_bytes() {
                    b"yukines_palette" => PALETTE.load(Ordering::Relaxed),
                    b"yukines_overscan_top" | b"yukines_overscan_bottom" => c"0".as_ptr(),
                    b"yukines_color_saturation" => match SAT_VAL.load(Ordering::Relaxed) {
                        -100 => c"-100".as_ptr(),
                        _ => c"0".as_ptr(),
                    },
                    b"yukines_composite_video" => match COMP_MODE.load(Ordering::Relaxed) {
                        1 => c"ntsc_svideo".as_ptr(),
                        2 => c"ntsc_composite".as_ptr(),
                        _ => c"off".as_ptr(),
                    },
                    _ => return false,
                };
                true
            }
            _ => unsafe { environment(command, data) },
        }
    }

    unsafe extern "C" fn video_sample(data: *const c_void, width: u32, height: u32, pitch: usize) {
        if !data.is_null() && width > 0 && height > 0 {
            let row = unsafe { data.cast::<u8>().add((height as usize / 2) * pitch) };
            let px = unsafe { *row.cast::<u32>().add(width as usize / 2) };
            PIXEL.store(px, Ordering::Relaxed);
        }
        LAST_WIDTH.store(width as usize, Ordering::Relaxed);
        LAST_HEIGHT.store(height as usize, Ordering::Relaxed);
    }

    let _guard = TestSessionGuard::acquire();
    let dir = yukines_tests::TempDirGuard::new("libretro-pal512");
    // 512-color (1536-byte) palette: bank 0 is (0x10, 0x20, 0x30), bank 1 (red emphasis)
    // is a distinctive non-gray color (0xE0, 0x40, 0x20).
    let mut pal = vec![0u8; 1536];
    for c in 0..64 {
        pal[c * 3..c * 3 + 3].copy_from_slice(&[0x10, 0x20, 0x30]);
        let b1 = (64 + c) * 3;
        pal[b1..b1 + 3].copy_from_slice(&[0xE0, 0x40, 0x20]);
    }
    std::fs::write(dir.join("yukines.pal"), &pal).unwrap();
    let dir_c = CString::new(dir.path().to_string_lossy().as_ref()).unwrap();
    DIR_PTR.store(dir_c.as_ptr().cast_mut(), Ordering::Relaxed);
    SAT_VAL.store(0, Ordering::Relaxed);
    COMP_MODE.store(0, Ordering::Relaxed);
    VAR_DIRTY.store(false, Ordering::Relaxed);
    *DISPLAY_MAP.lock().unwrap() = Some(HashMap::new());

    retro_set_environment(Some(env_p1_2));
    retro_set_video_refresh(Some(video_sample));
    retro_set_audio_sample_batch(Some(audio_batch));
    retro_set_input_poll(Some(input_poll));
    retro_set_input_state(Some(input_state));
    retro_init();

    // Use color $00 for the backdrop and enable red emphasis ($2001 = $20).
    let mut rom = build(Spec {
        prg_banks16k: 2,
        ..Default::default()
    });
    let code: &[u8] = &[
        0xA9, 0x3F, 0x8D, 0x06, 0x20, 0xA9, 0x00, 0x8D, 0x06, 0x20,
        0x8D, 0x07, 0x20, 0x8D, 0x06, 0x20, 0x8D, 0x06, 0x20,
        0xA9, 0x20, 0x8D, 0x01, 0x20, 0x4C, 0x18, 0x80,
    ];
    rom[16..16 + code.len()].copy_from_slice(code);
    rom[16 + 32768 - 4..16 + 32768 - 2].copy_from_slice(&[0x00, 0x80]);

    let info = retro_game_info {
        path: c"pal512.nes".as_ptr(),
        data: rom.as_ptr().cast(),
        size: rom.len(),
        meta: std::ptr::null(),
    };
    assert!(retro_load_game(&info));
    retro_run();
    retro_run();

    // Bank 1 emphasis color from 1536-byte .pal must be rendered verbatim!
    assert_eq!(PIXEL.load(Ordering::Relaxed) & 0x00FF_FFFF, 0x00E0_4020);

    // Switch the single palette option live and sample the first emphasized bank.
    let presets = [
        (c"fbx_smooth_v2", 0x6A4F4F),
        (c"wavebeam", 0x6B5050),
        (c"royaltea", 0x5A484B),
        (c"arcade_rgb", 0x6D5151),
        (c"2c02_default", 0x63463E),
        (c"2c02g_j", 0x644740),
        (c"2c02g_u", 0x593A32),
        (c"2c07_pal", 0x604847),
        (c"2c03_rgb", 0xFF6D6D),
        (c"2c02g_ntsc", 0x58372C),
        (c"pally_2c07_pal", 0x553A39),
        (c"persune_neutral", 0x62493F),
        (c"2c05_99", 0xCC8383),
        (c"custom", 0xE04020),
    ];
    for (key, rgb) in presets {
        PALETTE.store(key.as_ptr().cast_mut(), Ordering::Relaxed);
        VAR_DIRTY.store(true, Ordering::Release);
        retro_run();
        assert_eq!(PIXEL.load(Ordering::Relaxed) & 0x00FF_FFFF, rgb, "{key:?}");
    }

    // In RGB mode (composite off), all 5 composite tuning options must be hidden.
    {
        let map = DISPLAY_MAP.lock().unwrap();
        let vis = map.as_ref().unwrap();
        for key in [
            "yukines_composite_sharpness",
            "yukines_composite_artifacts",
            "yukines_composite_bleed",
            "yukines_composite_fringing",
            "yukines_composite_resolution",
        ] {
            assert_eq!(vis.get(key).copied(), Some(false), "{key} should be hidden when composite=off");
        }
    }

    // Setting saturation = -100 turns the output grayscale (R == G == B).
    SAT_VAL.store(-100, Ordering::Relaxed);
    VAR_DIRTY.store(true, Ordering::Release);
    retro_run();
    let px = PIXEL.load(Ordering::Relaxed);
    let (r, g, b) = ((px >> 16) & 0xFF, (px >> 8) & 0xFF, px & 0xFF);
    assert_eq!(r, g);
    assert_eq!(g, b);

    // Switching to ntsc_svideo shows sharpness/bleed/fringing/resolution, keeps artifacts hidden.
    COMP_MODE.store(1, Ordering::Relaxed);
    VAR_DIRTY.store(true, Ordering::Release);
    retro_run();
    {
        let map = DISPLAY_MAP.lock().unwrap();
        let vis = map.as_ref().unwrap();
        assert_eq!(vis.get("yukines_composite_artifacts").copied(), Some(false));
        for key in [
            "yukines_composite_sharpness",
            "yukines_composite_bleed",
            "yukines_composite_fringing",
            "yukines_composite_resolution",
        ] {
            assert_eq!(vis.get(key).copied(), Some(true), "{key} should be visible in ntsc_svideo");
        }
    }

    // Switching to ntsc_composite shows all 5 composite tuning options.
    COMP_MODE.store(2, Ordering::Relaxed);
    VAR_DIRTY.store(true, Ordering::Release);
    retro_run();
    {
        let map = DISPLAY_MAP.lock().unwrap();
        let vis = map.as_ref().unwrap();
        for key in [
            "yukines_composite_sharpness",
            "yukines_composite_artifacts",
            "yukines_composite_bleed",
            "yukines_composite_fringing",
            "yukines_composite_resolution",
        ] {
            assert_eq!(vis.get(key).copied(), Some(true), "{key} should be visible in ntsc_composite");
        }
    }

    retro_unload_game();

    // Famicom 3D System shutter cartridges (NES 2.0 input device 0x1D) disable composite
    // decoding in the core, so all 6 composite options must be hidden even when composite=ntsc_composite.
    let mut shutter_rom = build(Spec {
        prg_banks16k: 2,
        nes2: true,
        ..Default::default()
    });
    shutter_rom[15] = 0x1D; // Famicom 3D System shutter
    shutter_rom[16..16 + 3].copy_from_slice(&[0x4C, 0x00, 0x80]);
    shutter_rom[16 + 32768 - 4..16 + 32768 - 2].copy_from_slice(&[0x00, 0x80]);
    let shutter_info = retro_game_info {
        path: c"shutter3d.nes".as_ptr(),
        data: shutter_rom.as_ptr().cast(),
        size: shutter_rom.len(),
        meta: std::ptr::null(),
    };
    assert!(retro_load_game(&shutter_info));
    {
        let map = DISPLAY_MAP.lock().unwrap();
        let vis = map.as_ref().unwrap();
        for key in [
            "yukines_composite_merge_fields",
            "yukines_composite_sharpness",
            "yukines_composite_artifacts",
            "yukines_composite_bleed",
            "yukines_composite_fringing",
            "yukines_composite_resolution",
        ] {
            assert_eq!(
                vis.get(key).copied(),
                Some(false),
                "{key} must be hidden for Famicom 3D shutter cartridges"
            );
        }
    }
    retro_unload_game();
    DIR_PTR.store(std::ptr::null_mut(), Ordering::Relaxed);
}

#[test]
fn audio_video_enable_skips_callbacks_and_preserves_determinism() {
    use std::sync::atomic::AtomicI32;

    static AV_FLAGS: AtomicI32 = AtomicI32::new(3);
    static VAR_DIRTY: AtomicBool = AtomicBool::new(false);
    static BRIGHTNESS_HIGH: AtomicBool = AtomicBool::new(false);
    static EXPANSION_LIGHTGUN: AtomicBool = AtomicBool::new(false);
    static REENTRANT_AV_OK: AtomicUsize = AtomicUsize::new(0);
    static VID_CALLS: AtomicUsize = AtomicUsize::new(0);
    static AUD_FRAMES: AtomicUsize = AtomicUsize::new(0);
    static LAST_FRAME: Mutex<Vec<u32>> = Mutex::new(Vec::new());
    static LAST_AUDIO: Mutex<Vec<i16>> = Mutex::new(Vec::new());

    unsafe extern "C" fn env_av(command: u32, data: *mut c_void) -> bool {
        match command {
            RETRO_ENVIRONMENT_GET_AUDIO_VIDEO_ENABLE => {
                // Re-enter the core from inside GET_AUDIO_VIDEO_ENABLE to verify CORE is unlocked.
                let mut av = retro_system_av_info::default();
                retro_get_system_av_info(&mut av);
                let _ = retro_serialize_size();
                REENTRANT_AV_OK.fetch_add(1, Ordering::Relaxed);
                if !data.is_null() {
                    unsafe { *data.cast::<i32>() = AV_FLAGS.load(Ordering::Relaxed) };
                }
                true
            }
            RETRO_ENVIRONMENT_GET_VARIABLE_UPDATE => {
                if !data.is_null() {
                    unsafe { *data.cast::<bool>() = VAR_DIRTY.swap(false, Ordering::Relaxed) };
                }
                true
            }
            RETRO_ENVIRONMENT_GET_VARIABLE => {
                let variable = unsafe { &mut *data.cast::<retro_variable>() };
                let key = unsafe { CStr::from_ptr(variable.key) };
                variable.value = match key.to_bytes() {
                    b"yukines_composite_video" => c"ntsc_composite".as_ptr(),
                    b"yukines_audio_profile" => c"rf".as_ptr(),
                    b"yukines_audio_stereo" => c"enabled".as_ptr(),
                    b"yukines_stereo_delay_ms" => c"30".as_ptr(),
                    b"yukines_reduce_dmc_popping" => c"enabled".as_ptr(),
                    b"yukines_expansion_device" => {
                        if EXPANSION_LIGHTGUN.load(Ordering::Relaxed) {
                            c"city_patrolman".as_ptr()
                        } else {
                            c"none".as_ptr()
                        }
                    }
                    b"yukines_overscan_top" | b"yukines_overscan_bottom" => c"0".as_ptr(),
                    b"yukines_color_brightness" => {
                        if BRIGHTNESS_HIGH.load(Ordering::Relaxed) {
                            c"40".as_ptr()
                        } else {
                            c"0".as_ptr()
                        }
                    }
                    _ => return false,
                };
                true
            }
            _ => unsafe { environment(command, data) },
        }
    }

    unsafe extern "C" fn vid_capture(data: *const c_void, width: u32, height: u32, pitch: usize) {
        VID_CALLS.fetch_add(1, Ordering::Relaxed);
        if !data.is_null() && width > 0 && height > 0 {
            let mut buf = LAST_FRAME.lock().unwrap();
            buf.clear();
            let stride = pitch / std::mem::size_of::<u32>();
            for y in 0..height as usize {
                let row = unsafe { std::slice::from_raw_parts(data.cast::<u32>().add(y * stride), width as usize) };
                buf.extend_from_slice(row);
            }
        }
    }

    unsafe extern "C" fn aud_count(data: *const i16, frames: usize) -> usize {
        AUD_FRAMES.fetch_add(frames, Ordering::Relaxed);
        if !data.is_null() && frames > 0 {
            let slice = unsafe { std::slice::from_raw_parts(data, frames * 2) };
            LAST_AUDIO.lock().unwrap().extend_from_slice(slice);
        }
        frames
    }

    // ROM sets a visible non-black background palette, enables rendering + NMI + pulse 1 sound
    // so both NTSC composite phase and audio filter_state evolve across frames.
    let mut rom = build(Spec {
        prg_banks16k: 2,
        ..Default::default()
    });
    let reset: &[u8] = &[
        0xA9, 0x3F, 0x8D, 0x06, 0x20, // PPUADDR = $3F00
        0xA9, 0x00, 0x8D, 0x06, 0x20,
        0xA9, 0x16, 0x8D, 0x07, 0x20, // backdrop color = $16 (vivid red for chroma phase sensitivity)
        0xA9, 0x0A, 0x8D, 0x01, 0x20, // PPUMASK: show background
        0xA9, 0x01, 0x8D, 0x15, 0x40, // enable pulse 1
        0xA9, 0xBF, 0x8D, 0x00, 0x40,
        0xA9, 0x80, 0x8D, 0x02, 0x40,
        0xA9, 0x08, 0x8D, 0x03, 0x40,
        0xA9, 0x80, 0x8D, 0x00, 0x20, // enable NMI
        0x4C, 0x2D, 0x80,
    ];
    // NMI increments $00 and alternates $4011 between 0x00 and 0x7E so dmc_offset evolves too.
    let nmi: &[u8] = &[
        0xE6, 0x00, // INC $00
        0xA5, 0x00, // LDA $00
        0x29, 0x01, // AND #$01
        0xF0, 0x02, // BEQ +2
        0xA9, 0x7E, // LDA #$7E
        0x8D, 0x11, 0x40, // STA $4011
        0x40, // RTI
    ];
    rom[16..16 + reset.len()].copy_from_slice(reset);
    rom[16 + 0x40..16 + 0x40 + nmi.len()].copy_from_slice(nmi);
    rom[16 + 0x7FFA..16 + 0x7FFC].copy_from_slice(&[0x40, 0x80]);
    rom[16 + 0x7FFC..16 + 0x7FFE].copy_from_slice(&[0x00, 0x80]);

    let _guard = TestSessionGuard::acquire();
    AV_FLAGS.store(3, Ordering::Relaxed);
    VAR_DIRTY.store(false, Ordering::Relaxed);
    BRIGHTNESS_HIGH.store(false, Ordering::Relaxed);
    EXPANSION_LIGHTGUN.store(false, Ordering::Relaxed);
    REENTRANT_AV_OK.store(0, Ordering::Relaxed);
    VID_CALLS.store(0, Ordering::Relaxed);
    AUD_FRAMES.store(0, Ordering::Relaxed);
    LAST_FRAME.lock().unwrap().clear();
    LAST_AUDIO.lock().unwrap().clear();

    retro_set_environment(Some(env_av));
    retro_set_video_refresh(Some(vid_capture));
    retro_set_audio_sample_batch(Some(aud_count));
    retro_set_input_poll(Some(input_poll));
    retro_set_input_state(Some(input_state));
    retro_init();

    let info = retro_game_info {
        path: c"av_enable.nes".as_ptr(),
        data: rom.as_ptr().cast(),
        size: rom.len(),
        meta: std::ptr::null(),
    };
    assert!(retro_load_game(&info));

    // Advance 3 frames with AV enabled (filling the 30 ms stereo delay line & composite phase)
    // and capture rollback anchor snapshot S.
    for _ in 0..3 {
        retro_run();
    }
    assert!(REENTRANT_AV_OK.load(Ordering::Relaxed) >= 3);
    let state_len = retro_serialize_size();
    let mut snap_frame3 = vec![0u8; state_len];
    assert!(retro_serialize(snap_frame3.as_mut_ptr().cast(), state_len));
    // YLRSTATE is a 28-byte trailer at the end of the serialized buffer; byte 11 packs phases.
    let phase_byte_idx = state_len - 28 + 11;
    assert_ne!(
        snap_frame3[phase_byte_idx], 0,
        "YLRSTATE tail[11] must persist packed composite subcarrier phases"
    );

    // Reference path: frame 4 (first audible frame after S) through frame 6 with AV enabled.
    LAST_AUDIO.lock().unwrap().clear();
    retro_run();
    let ref_frame4_audio = LAST_AUDIO.lock().unwrap().clone();
    assert!(!ref_frame4_audio.is_empty());
    assert!(
        ref_frame4_audio.chunks_exact(2).any(|lr| lr[0] != lr[1]),
        "30 ms stereo delay must produce distinct L/R samples"
    );
    retro_run();
    LAST_AUDIO.lock().unwrap().clear();
    retro_run();
    let ram_len = retro_get_memory_size(RETRO_MEMORY_SYSTEM_RAM);
    let read_ram = || {
        unsafe {
            std::slice::from_raw_parts(retro_get_memory_data(RETRO_MEMORY_SYSTEM_RAM).cast::<u8>(), ram_len)
        }
        .to_vec()
    };
    let ref_ram = read_ram();
    let ref_frame = LAST_FRAME.lock().unwrap().clone();
    let ref_audio = LAST_AUDIO.lock().unwrap().clone();
    let mut ref_state = vec![0u8; state_len];
    assert!(retro_serialize(ref_state.as_mut_ptr().cast(), state_len));
    assert_eq!(ref_frame.len(), 512 * 240);
    assert!(!ref_audio.is_empty());

    // Immediate first-frame rollback check: live delay line & HPF history have diverged by 3 frames;
    // restoring S and immediately presenting frame 4 must produce bit-exact stereo-delayed PCM!
    assert!(retro_unserialize(snap_frame3.as_ptr().cast(), snap_frame3.len()));
    LAST_AUDIO.lock().unwrap().clear();
    AV_FLAGS.store(3, Ordering::Relaxed);
    retro_run();
    let rb_frame4_audio = LAST_AUDIO.lock().unwrap().clone();
    assert_eq!(
        rb_frame4_audio, ref_frame4_audio,
        "First audible stereo-delayed frame immediately after rollback must match bit-for-bit"
    );

    // Rollback + Run-Ahead replay: unserialize S again, run frames 4..5 with AV=0 (no callbacks),
    // then frame 6 with AV=3 -> must match reference bit-for-bit!
    assert!(retro_unserialize(snap_frame3.as_ptr().cast(), snap_frame3.len()));
    VID_CALLS.store(0, Ordering::Relaxed);
    AUD_FRAMES.store(0, Ordering::Relaxed);
    LAST_FRAME.lock().unwrap().clear();
    LAST_AUDIO.lock().unwrap().clear();

    AV_FLAGS.store(0, Ordering::Relaxed);
    retro_run();
    retro_run();
    assert_eq!(VID_CALLS.load(Ordering::Relaxed), 0);
    assert_eq!(AUD_FRAMES.load(Ordering::Relaxed), 0);

    AV_FLAGS.store(3, Ordering::Relaxed);
    retro_run();
    assert_eq!(VID_CALLS.load(Ordering::Relaxed), 1);
    assert!(AUD_FRAMES.load(Ordering::Relaxed) > 600);

    let rb_ram = read_ram();
    let rb_frame = LAST_FRAME.lock().unwrap().clone();
    let rb_audio = LAST_AUDIO.lock().unwrap().clone();
    let mut rb_state = vec![0u8; state_len];
    assert!(retro_serialize(rb_state.as_mut_ptr().cast(), state_len));

    assert_eq!(rb_ram, ref_ram, "RAM must match bit-for-bit after rollback + AV=0 replay");
    assert_eq!(
        rb_frame, ref_frame,
        "NTSC composite frame 6 must match bit-for-bit after rollback (including subcarrier phase)"
    );
    assert_eq!(
        rb_audio, ref_audio,
        "Audio PCM on frame 6 must match bit-for-bit after rollback + AV=0 replay"
    );
    assert_eq!(
        rb_state, ref_state,
        "Serialized state must match bit-for-bit after rollback + AV=0 replay"
    );

    // Verify independent video-only (1), audio-only (2), and hard-disable-audio (8) bits, plus
    // option & expansion changes while video is disabled deferring composite redraw until video resumes.
    VID_CALLS.store(0, Ordering::Relaxed);
    AUD_FRAMES.store(0, Ordering::Relaxed);
    AV_FLAGS.store(1, Ordering::Relaxed);
    retro_run();
    assert_eq!(VID_CALLS.load(Ordering::Relaxed), 1);
    assert_eq!(AUD_FRAMES.load(Ordering::Relaxed), 0);

    VID_CALLS.store(0, Ordering::Relaxed);
    AUD_FRAMES.store(0, Ordering::Relaxed);
    AV_FLAGS.store(2, Ordering::Relaxed);
    retro_run();
    assert_eq!(VID_CALLS.load(Ordering::Relaxed), 0);
    assert!(AUD_FRAMES.load(Ordering::Relaxed) > 600);

    VID_CALLS.store(0, Ordering::Relaxed);
    AUD_FRAMES.store(0, Ordering::Relaxed);
    BRIGHTNESS_HIGH.store(true, Ordering::Relaxed);
    EXPANSION_LIGHTGUN.store(true, Ordering::Relaxed);
    VAR_DIRTY.store(true, Ordering::Relaxed);
    AV_FLAGS.store(8, Ordering::Relaxed); // hard_disable_audio + video=0 + audio=0
    retro_run();
    assert_eq!(VID_CALLS.load(Ordering::Relaxed), 0);
    assert_eq!(AUD_FRAMES.load(Ordering::Relaxed), 0);

    AV_FLAGS.store(1, Ordering::Relaxed);
    retro_run();
    assert_eq!(VID_CALLS.load(Ordering::Relaxed), 1);
    assert_ne!(
        *LAST_FRAME.lock().unwrap(),
        ref_frame,
        "Brightness/expansion changes applied during video-disabled frame must take effect once video resumes"
    );

    // Legacy YLRSTATE compatibility (tail[11] == 0) must load; out-of-range nibbles and
    // malformed AMIX blocks (e.g. accum_count == i32::MAX) must reject cleanly.
    let mut legacy_snap = snap_frame3.clone();
    legacy_snap[phase_byte_idx] = 0x00;
    assert!(retro_unserialize(legacy_snap.as_ptr().cast(), legacy_snap.len()));

    let mut bad_amix_snap = snap_frame3.clone();
    let state_payload_len =
        u32::from_le_bytes(bad_amix_snap[state_len - 28..state_len - 24].try_into().unwrap()) as usize;
    assert_eq!(&bad_amix_snap[state_payload_len..state_payload_len + 4], b"AMIX");
    // Corrupt accum_count (at AMIX payload offset +8, right after f64 accum) to i32::MAX.
    bad_amix_snap[state_payload_len + 8 + 8..state_payload_len + 8 + 12]
        .copy_from_slice(&i32::MAX.to_le_bytes());
    assert!(
        !retro_unserialize(bad_amix_snap.as_ptr().cast(), bad_amix_snap.len()),
        "malformed AMIX accum_count must be rejected"
    );

    let mut bad_phase_snap = snap_frame3;
    bad_phase_snap[phase_byte_idx] = 0xDD; // nibbles 13 > 12 are invalid
    assert!(!retro_unserialize(bad_phase_snap.as_ptr().cast(), bad_phase_snap.len()));

    retro_unload_game();
}

#[test]
fn log_interface_and_message_ext_with_legacy_fallback_report_bios_errors() {
    static LOG_QUERIED: AtomicBool = AtomicBool::new(false);
    static MSG_VER_FAIL: AtomicBool = AtomicBool::new(false);
    static MSG_VER: AtomicU32 = AtomicU32::new(1);
    static EXT_MSGS: Mutex<Vec<(u32, String)>> = Mutex::new(Vec::new());
    static LEGACY_MSGS: Mutex<Vec<(u32, String)>> = Mutex::new(Vec::new());
    static REENTRANT_OK: AtomicUsize = AtomicUsize::new(0);

    unsafe extern "C" fn env_msg(command: u32, data: *mut c_void) -> bool {
        match command {
            RETRO_ENVIRONMENT_GET_LOG_INTERFACE => {
                LOG_QUERIED.store(!data.is_null(), Ordering::Relaxed);
                // Return false to verify the core never dereferences an unpopulated log callback.
                false
            }
            RETRO_ENVIRONMENT_GET_MESSAGE_INTERFACE_VERSION => {
                if !data.is_null() {
                    // Always write MSG_VER even when returning false, proving a `false` return
                    // forces version 0 fallback instead of trusting the output buffer.
                    unsafe { *data.cast::<u32>() = MSG_VER.load(Ordering::Relaxed) };
                }
                !MSG_VER_FAIL.load(Ordering::Relaxed)
            }
            RETRO_ENVIRONMENT_SET_MESSAGE_EXT => {
                // Re-enter the core from inside the frontend callback: would deadlock if CORE
                // mutex were still held during event dispatch.
                let mut av = retro_system_av_info::default();
                retro_get_system_av_info(&mut av);
                let _ = retro_serialize_size();
                REENTRANT_OK.fetch_add(1, Ordering::Relaxed);
                if !data.is_null() {
                    let m = unsafe { &*data.cast::<retro_message_ext>() };
                    if !m.msg.is_null() {
                        let text = unsafe { CStr::from_ptr(m.msg) }.to_string_lossy().into_owned();
                        EXT_MSGS.lock().unwrap().push((m.level, text));
                    }
                }
                true
            }
            RETRO_ENVIRONMENT_SET_MESSAGE => {
                let mut av = retro_system_av_info::default();
                retro_get_system_av_info(&mut av);
                REENTRANT_OK.fetch_add(1, Ordering::Relaxed);
                if !data.is_null() {
                    let m = unsafe { &*data.cast::<retro_message>() };
                    if !m.msg.is_null() {
                        let text = unsafe { CStr::from_ptr(m.msg) }.to_string_lossy().into_owned();
                        LEGACY_MSGS.lock().unwrap().push((m.frames, text));
                    }
                }
                true
            }
            _ => unsafe { environment(command, data) },
        }
    }

    // Minimal valid FDS image (requires missing disksys.rom BIOS).
    let mut fds = vec![0u8; 16 + 65_500];
    fds[0..4].copy_from_slice(b"FDS\x1a");
    fds[4] = 1;

    // 1. Modern frontend (message interface v1): queries log interface and delivers SET_MESSAGE_EXT
    //    outside the CORE lock (verified via re-entrant core API calls inside the callback).
    {
        let _guard = TestSessionGuard::acquire();
        LOG_QUERIED.store(false, Ordering::Relaxed);
        MSG_VER_FAIL.store(false, Ordering::Relaxed);
        MSG_VER.store(1, Ordering::Relaxed);
        REENTRANT_OK.store(0, Ordering::Relaxed);
        EXT_MSGS.lock().unwrap().clear();
        LEGACY_MSGS.lock().unwrap().clear();

        retro_set_environment(Some(env_msg));
        retro_init();
        assert!(
            LOG_QUERIED.load(Ordering::Relaxed),
            "retro_set_environment must query RETRO_ENVIRONMENT_GET_LOG_INTERFACE"
        );
        let info = retro_game_info {
            path: c"missing_bios.fds".as_ptr(),
            data: fds.as_ptr().cast(),
            size: fds.len(),
            meta: std::ptr::null(),
        };
        assert!(!retro_load_game(&info));

        let ext = EXT_MSGS.lock().unwrap();
        assert!(
            ext.iter().any(|(lvl, msg)| *lvl == RETRO_LOG_ERROR && msg.to_lowercase().contains("fds")),
            "expected FDS BIOS error in SET_MESSAGE_EXT, got {ext:?}"
        );
        assert!(LEGACY_MSGS.lock().unwrap().is_empty());
        assert!(REENTRANT_OK.load(Ordering::Relaxed) >= 1);
    }

    // 2. Frontend returning `false` from GET_MESSAGE_INTERFACE_VERSION (even after writing 1 to
    //    the output pointer) must fall back cleanly to legacy SET_MESSAGE.
    {
        let _guard = TestSessionGuard::acquire();
        MSG_VER_FAIL.store(true, Ordering::Relaxed);
        MSG_VER.store(1, Ordering::Relaxed);
        REENTRANT_OK.store(0, Ordering::Relaxed);
        EXT_MSGS.lock().unwrap().clear();
        LEGACY_MSGS.lock().unwrap().clear();

        retro_set_environment(Some(env_msg));
        retro_init();
        let info = retro_game_info {
            path: c"missing_bios.fds".as_ptr(),
            data: fds.as_ptr().cast(),
            size: fds.len(),
            meta: std::ptr::null(),
        };
        assert!(!retro_load_game(&info));

        assert!(EXT_MSGS.lock().unwrap().is_empty());
        let legacy = LEGACY_MSGS.lock().unwrap();
        assert!(
            legacy.iter().any(|(frames, msg)| *frames >= 60 && msg.to_lowercase().contains("fds")),
            "expected fallback SET_MESSAGE for missing FDS BIOS, got {legacy:?}"
        );
        assert!(REENTRANT_OK.load(Ordering::Relaxed) >= 1);
    }
}

#[test]
fn dynamic_input_descriptors_and_nsf_vs_snes_controls() {
    static BUTTON_MASK: AtomicU32 = AtomicU32::new(0);
    static DESCS: Mutex<Vec<(u32, u32, String)>> = Mutex::new(Vec::new());
    static OSD_MSGS: Mutex<Vec<String>> = Mutex::new(Vec::new());
    static REENTRANT_DESC_OK: AtomicUsize = AtomicUsize::new(0);

    unsafe extern "C" fn env_dyn(command: u32, data: *mut c_void) -> bool {
        match command {
            RETRO_ENVIRONMENT_SET_INPUT_DESCRIPTORS => {
                // Re-enter core from inside descriptor callback to verify CORE lock is released.
                let _ = retro_serialize_size();
                REENTRANT_DESC_OK.fetch_add(1, Ordering::Relaxed);
                let mut list = DESCS.lock().unwrap();
                list.clear();
                if !data.is_null() {
                    let mut ptr = data.cast::<retro_input_descriptor>();
                    loop {
                        let d = unsafe { &*ptr };
                        if d.description.is_null() {
                            break;
                        }
                        let text = unsafe { CStr::from_ptr(d.description) }
                            .to_string_lossy()
                            .into_owned();
                        list.push((d.port, d.id, text));
                        ptr = unsafe { ptr.add(1) };
                    }
                }
                true
            }
            RETRO_ENVIRONMENT_GET_MESSAGE_INTERFACE_VERSION => {
                if !data.is_null() {
                    unsafe { *data.cast::<u32>() = 1 };
                }
                true
            }
            RETRO_ENVIRONMENT_SET_MESSAGE_EXT => {
                if !data.is_null() {
                    let m = unsafe { &*data.cast::<retro_message_ext>() };
                    if !m.msg.is_null() {
                        OSD_MSGS
                            .lock()
                            .unwrap()
                            .push(unsafe { CStr::from_ptr(m.msg) }.to_string_lossy().into_owned());
                    }
                }
                true
            }
            _ => unsafe { environment(command, data) },
        }
    }

    unsafe extern "C" fn state_dyn(port: u32, device: u32, _index: u32, id: u32) -> i16 {
        if port == 0 && device == RETRO_DEVICE_JOYPAD && id < 16 {
            i16::from((BUTTON_MASK.load(Ordering::Relaxed) & (1u32 << id)) != 0)
        } else {
            0
        }
    }

    // --- 1. NSF dynamic descriptors + track switching via RetroPad + OSD ---
    {
        let _guard = TestSessionGuard::acquire();
        BUTTON_MASK.store(0, Ordering::Relaxed);
        DESCS.lock().unwrap().clear();
        OSD_MSGS.lock().unwrap().clear();
        REENTRANT_DESC_OK.store(0, Ordering::Relaxed);

        retro_set_environment(Some(env_dyn));
        retro_set_video_refresh(Some(video));
        retro_set_audio_sample_batch(Some(audio_batch));
        retro_set_input_poll(Some(input_poll));
        retro_set_input_state(Some(state_dyn));
        retro_init();

        // Build minimal 3-song NSF with title "TestTune".
        let mut nsf = [0u8; 128 + 16];
        nsf[0..5].copy_from_slice(b"NESM\x1a");
        nsf[5] = 1; // version
        nsf[6] = 3; // total songs
        nsf[7] = 1; // starting song
        nsf[8..10].copy_from_slice(&0x8000u16.to_le_bytes()); // load
        nsf[10..12].copy_from_slice(&0x8000u16.to_le_bytes()); // init
        nsf[12..14].copy_from_slice(&0x8000u16.to_le_bytes()); // play
        nsf[14..22].copy_from_slice(b"TestTune");
        nsf[0x6E..0x70].copy_from_slice(&16666u16.to_le_bytes());
        nsf[128] = 0x60; // RTS

        let info = retro_game_info {
            path: c"tracks.nsf".as_ptr(),
            data: nsf.as_ptr().cast(),
            size: nsf.len(),
            meta: std::ptr::null(),
        };
        assert!(retro_load_game(&info));
        assert!(REENTRANT_DESC_OK.load(Ordering::Relaxed) >= 1);
        {
            let descs = DESCS.lock().unwrap();
            assert!(descs.iter().any(|(_, id, s)| *id == RETRO_DEVICE_ID_JOYPAD_R && s == "Next Track"));
            assert!(descs.iter().any(|(_, id, s)| *id == RETRO_DEVICE_ID_JOYPAD_L && s == "Previous Track"));
            assert!(descs.iter().any(|(_, id, s)| *id == RETRO_DEVICE_ID_JOYPAD_START && s == "Restart Track"));
        }
        assert_eq!(OSD_MSGS.lock().unwrap().last().map(String::as_str), Some("[1/3] TestTune"));

        // Press R -> track 2
        BUTTON_MASK.store(1 << RETRO_DEVICE_ID_JOYPAD_R, Ordering::Relaxed);
        retro_run();
        assert_eq!(OSD_MSGS.lock().unwrap().last().map(String::as_str), Some("[2/3] TestTune"));
        // Holding R does not repeat.
        let count_after_r = OSD_MSGS.lock().unwrap().len();
        retro_run();
        assert_eq!(OSD_MSGS.lock().unwrap().len(), count_after_r);

        // Release, then press L twice -> 1 then wrap to 3
        BUTTON_MASK.store(0, Ordering::Relaxed);
        retro_run();
        BUTTON_MASK.store(1 << RETRO_DEVICE_ID_JOYPAD_L, Ordering::Relaxed);
        retro_run();
        assert_eq!(OSD_MSGS.lock().unwrap().last().map(String::as_str), Some("[1/3] TestTune"));
        BUTTON_MASK.store(0, Ordering::Relaxed);
        retro_run();
        BUTTON_MASK.store(1 << RETRO_DEVICE_ID_JOYPAD_L, Ordering::Relaxed);
        retro_run();
        assert_eq!(OSD_MSGS.lock().unwrap().last().map(String::as_str), Some("[3/3] TestTune"));

        retro_unload_game();
    }

    // --- 2. VS System descriptors + Coin 1 (L), Coin 2 (R), Service (R2) ---
    {
        let _guard = TestSessionGuard::acquire();
        BUTTON_MASK.store(0, Ordering::Relaxed);
        DESCS.lock().unwrap().clear();

        retro_set_environment(Some(env_dyn));
        retro_set_video_refresh(Some(video));
        retro_set_audio_sample_batch(Some(audio_batch));
        retro_set_input_poll(Some(input_poll));
        retro_set_input_state(Some(state_dyn));
        retro_init();

        // VS System ROM (console_type=1) continuously samples $4016 into RAM $10 (OR-accumulated).
        let mut rom = build(Spec {
            prg_banks16k: 2,
            nes2: true,
            ..Default::default()
        });
        rom[7] |= 0x01; // VS System
        let code: &[u8] = &[
            0xAD, 0x16, 0x40, // LDA $4016
            0x05, 0x10, // ORA $10
            0x85, 0x10, // STA $10
            0x4C, 0x00, 0x80,
        ];
        rom[16..16 + code.len()].copy_from_slice(code);
        rom[16 + 32768 - 4..16 + 32768 - 2].copy_from_slice(&[0x00, 0x80]);

        let info = retro_game_info {
            path: c"vs_coins.nes".as_ptr(),
            data: rom.as_ptr().cast(),
            size: rom.len(),
            meta: std::ptr::null(),
        };
        assert!(retro_load_game(&info));
        {
            let descs = DESCS.lock().unwrap();
            assert!(descs.iter().any(|(p, id, s)| *p == 0 && *id == RETRO_DEVICE_ID_JOYPAD_L && s == "Insert Coin 1"));
            assert!(descs.iter().any(|(p, id, s)| *p == 0 && *id == RETRO_DEVICE_ID_JOYPAD_R && s == "Insert Coin 2"));
            assert!(descs.iter().any(|(p, id, s)| *p == 0 && *id == RETRO_DEVICE_ID_JOYPAD_R2 && s == "VS Service Button"));
        }
        retro_run();
        let ram = retro_get_memory_data(RETRO_MEMORY_SYSTEM_RAM).cast::<u8>();
        assert_eq!(unsafe { *ram.add(0x10) } & 0x64, 0);

        // Press L (coin1 = bit 5 = 0x20), R (coin2 = bit 6 = 0x40), R2 (service = bit 2 = 0x04).
        BUTTON_MASK.store(
            (1 << RETRO_DEVICE_ID_JOYPAD_L)
                | (1 << RETRO_DEVICE_ID_JOYPAD_R)
                | (1 << RETRO_DEVICE_ID_JOYPAD_R2),
            Ordering::Relaxed,
        );
        retro_run();
        assert_eq!(
            unsafe { *ram.add(0x10) } & 0x64,
            0x64,
            "VS coin1 (0x20), coin2 (0x40), and service (0x04) must reach $4016"
        );
        retro_unload_game();
    }

    // --- 3. SNES 16-bit Joypad subclass, NES 2.0 0x2B override, and unserialize port reconciliation ---
    {
        let _guard = TestSessionGuard::acquire();
        BUTTON_MASK.store(0, Ordering::Relaxed);
        DESCS.lock().unwrap().clear();

        retro_set_environment(Some(env_dyn));
        retro_set_video_refresh(Some(video));
        retro_set_audio_sample_batch(Some(audio_batch));
        retro_set_input_poll(Some(input_poll));
        retro_set_input_state(Some(state_dyn));
        retro_init();

        // NES 2.0 ROM with default expansion 0x2B (SNES controllers): latches $4016, shifts 16
        // bits into scratch RAM[$22..$23], then publishes atomically to RAM[$20..$21].
        let mut rom = build(Spec {
            prg_banks16k: 2,
            nes2: true,
            ..Default::default()
        });
        rom[15] = 0x2B; // NES 2.0 default expansion: SNES controllers
        let code: &[u8] = &[
            // loop:
            0xA9, 0x01, 0x8D, 0x16, 0x40, // strobe 1
            0xA9, 0x00, 0x8D, 0x16, 0x40, // strobe 0
            0xA2, 0x08, // LDX #8 (low byte)
            // lo_loop:
            0xAD, 0x16, 0x40, // LDA $4016
            0x4A, // LSR A -> carry
            0x66, 0x22, // ROR $22
            0xCA, 0xD0, 0xF7, // DEX; BNE lo_loop (-9 bytes)
            0xA2, 0x08, // LDX #8 (high byte)
            // hi_loop:
            0xAD, 0x16, 0x40, // LDA $4016
            0x4A, // LSR A -> carry
            0x66, 0x23, // ROR $23
            0xCA, 0xD0, 0xF7, // DEX; BNE hi_loop (-9 bytes)
            0xA5, 0x22, 0x85, 0x20, // LDA $22; STA $20
            0xA5, 0x23, 0x85, 0x21, // LDA $23; STA $21
            0x4C, 0x00, 0x80, // JMP loop
        ];
        rom[16..16 + code.len()].copy_from_slice(code);
        rom[16 + 32768 - 4..16 + 32768 - 2].copy_from_slice(&[0x00, 0x80]);

        let info = retro_game_info {
            path: c"snes_pad.nes".as_ptr(),
            data: rom.as_ptr().cast(),
            size: rom.len(),
            meta: std::ptr::null(),
        };
        assert!(retro_load_game(&info));

        // Initially on Auto (RETRO_DEVICE_NONE): NES 2.0 0x2B auto-detects SNES descriptors.
        {
            let descs = DESCS.lock().unwrap();
            assert!(descs.iter().any(|(p, id, s)| *p == 0 && *id == RETRO_DEVICE_ID_JOYPAD_X && s == "X"));
            assert!(descs.iter().any(|(p, id, s)| *p == 0 && *id == RETRO_DEVICE_ID_JOYPAD_L && s == "L"));
        }

        // Explicitly override Port 0 to standard NES Joypad -> must override NES 2.0 0x2B auto-SNES!
        retro_set_controller_port_device(0, RETRO_DEVICE_JOYPAD);
        {
            let descs = DESCS.lock().unwrap();
            assert!(
                descs
                    .iter()
                    .any(|(p, id, s)| *p == 0 && *id == RETRO_DEVICE_ID_JOYPAD_X && s == "X (Turbo A)"),
                "explicit RETRO_DEVICE_JOYPAD must override NES 2.0 0x2B auto-SNES"
            );
        }
        // Save a state while Port 0 is NES Joypad.
        let state_len = retro_serialize_size();
        let mut nes_state = vec![0u8; state_len];
        assert!(retro_serialize(nes_state.as_mut_ptr().cast(), state_len));

        // Switch Port 0 to explicit SNES Joypad subclass -> descriptors refresh & 16-bit bits work.
        retro_set_controller_port_device(0, RETRO_DEVICE_SNES_JOYPAD);
        {
            let descs = DESCS.lock().unwrap();
            assert!(descs.iter().any(|(p, id, s)| *p == 0 && *id == RETRO_DEVICE_ID_JOYPAD_X && s == "X"));
            assert!(descs.iter().any(|(p, id, s)| *p == 0 && *id == RETRO_DEVICE_ID_JOYPAD_Y && s == "Y"));
            assert!(descs.iter().any(|(p, id, s)| *p == 0 && *id == RETRO_DEVICE_ID_JOYPAD_L && s == "L"));
            assert!(descs.iter().any(|(p, id, s)| *p == 0 && *id == RETRO_DEVICE_ID_JOYPAD_R && s == "R"));
        }
        // Hold B (bit 0), Y (bit 1), A (bit 8), X (bit 9), L (bit 10), R (bit 11).
        BUTTON_MASK.store(
            (1 << RETRO_DEVICE_ID_JOYPAD_B)
                | (1 << RETRO_DEVICE_ID_JOYPAD_Y)
                | (1 << RETRO_DEVICE_ID_JOYPAD_A)
                | (1 << RETRO_DEVICE_ID_JOYPAD_X)
                | (1 << RETRO_DEVICE_ID_JOYPAD_L)
                | (1 << RETRO_DEVICE_ID_JOYPAD_R),
            Ordering::Relaxed,
        );
        retro_run();
        let ram = retro_get_memory_data(RETRO_MEMORY_SYSTEM_RAM).cast::<u8>();
        assert_eq!(unsafe { *ram.add(0x20) }, 0x03, "SNES low byte B|Y should be 0x03");
        assert_eq!(unsafe { *ram.add(0x21) }, 0x0F, "SNES high byte A|X|L|R should be 0x0F");

        // Save state while Port 0 is SNES, then restore the earlier NES state while Port 0 is
        // still configured as SNES -> retro_unserialize must reconcile ports so SNES stays active!
        let mut snes_state = vec![0u8; state_len];
        assert!(retro_serialize(snes_state.as_mut_ptr().cast(), state_len));
        assert!(retro_unserialize(nes_state.as_ptr().cast(), nes_state.len()));
        {
            let descs = DESCS.lock().unwrap();
            assert!(
                descs.iter().any(|(p, id, s)| *p == 0 && *id == RETRO_DEVICE_ID_JOYPAD_X && s == "X"),
                "unserializing a NES-pad state while Port 0 is configured as SNES must keep SNES active"
            );
        }
        retro_run();
        assert_eq!(unsafe { *ram.add(0x20) }, 0x03);
        assert_eq!(unsafe { *ram.add(0x21) }, 0x0F);

        // Conversely: switch Port 0 back to NES Joypad, then unserialize the SNES state ->
        // Port 0 must remain NES Joypad (high 8 bits read 0xFF from standard NES pad, not 0x0F).
        retro_set_controller_port_device(0, RETRO_DEVICE_JOYPAD);
        assert!(retro_unserialize(snes_state.as_ptr().cast(), snes_state.len()));
        {
            let descs = DESCS.lock().unwrap();
            assert!(
                descs
                    .iter()
                    .any(|(p, id, s)| *p == 0 && *id == RETRO_DEVICE_ID_JOYPAD_X && s == "X (Turbo A)"),
                "unserializing a SNES-pad state while Port 0 is configured as NES must keep NES active"
            );
        }
        retro_run();
        assert_eq!(
            unsafe { *ram.add(0x21) },
            0xFF,
            "standard NES controller shifts 1s after bit 8, proving Port 0 stayed NES after unserialize"
        );
        retro_unload_game();
    }
}
