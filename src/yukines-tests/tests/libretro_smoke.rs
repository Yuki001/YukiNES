use std::ffi::{c_char, c_void, CStr, CString};
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, AtomicUsize, Ordering};
use std::sync::Mutex;

use yukines_libretro::sys::*;
use yukines_libretro::*;
use yukines_tests::synthetic_rom::{build, Spec};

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
            while cat_count <= 4 {
                let entry = unsafe { &*options.categories.add(cat_count) };
                if entry.key.is_null() {
                    break;
                }
                record_error(!entry.desc.is_null());
                cat_count += 1;
            }
            let mut def_count = 0usize;
            while def_count <= 16 {
                let entry = unsafe { &*options.definitions.add(def_count) };
                if entry.key.is_null() {
                    break;
                }
                record_error(!entry.desc.is_null());
                record_error(!entry.default_value.is_null());
                record_error(entry.values.iter().any(|v| v.value.is_null()));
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
            while count <= 40 {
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
                record_error(false);
                return false;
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
            while count <= 16 {
                let entry = unsafe { &*ptr.add(count) };
                if entry.key.is_null() {
                    break;
                }
                record_error(!entry.desc.is_null());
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
            while count <= 16 {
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
    assert_eq!(16, RETRO_ENVIRONMENT_SET_VARIABLES);
    assert_eq!(52, RETRO_ENVIRONMENT_GET_CORE_OPTIONS_VERSION);
    assert_eq!(53, RETRO_ENVIRONMENT_SET_CORE_OPTIONS);
    assert_eq!(67, RETRO_ENVIRONMENT_SET_CORE_OPTIONS_V2);
    assert_eq!(42 | 0x10000, RETRO_ENVIRONMENT_SET_SUPPORT_ACHIEVEMENTS);

    assert_eq!(2, RETRO_DEVICE_ID_LIGHTGUN_TRIGGER);
    assert_eq!(13, RETRO_DEVICE_ID_LIGHTGUN_SCREEN_X);
    assert_eq!(14, RETRO_DEVICE_ID_LIGHTGUN_SCREEN_Y);
    assert_eq!(15, RETRO_DEVICE_ID_LIGHTGUN_IS_OFFSCREEN);

    assert_eq!(128, RETRO_NUM_CORE_OPTION_VALUES_MAX);
    assert_eq!(
        2 * std::mem::size_of::<*mut c_void>(),
        std::mem::size_of::<retro_core_options_v2>()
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
    assert_eq!(4, OPTIONS_V2_CATEGORIES.load(Ordering::Relaxed));
    assert_eq!(16, OPTIONS_V2_DEFINITIONS.load(Ordering::Relaxed));
    assert!(ACHIEVEMENTS_SEEN.load(Ordering::Relaxed));
    assert!(DISK_EXT_SEEN.load(Ordering::Relaxed));

    // Read controller descriptions *after* retro_set_environment has returned.
    let port0_ptr = SAVED_PORT0_TYPES.load(Ordering::Relaxed);
    assert!(!port0_ptr.is_null());
    assert_eq!(4, SAVED_PORT0_COUNT.load(Ordering::Relaxed));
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
    assert_eq!(1, PIXEL_FORMAT_SEEN.load(Ordering::Relaxed));
    assert_eq!(40, INPUT_DESCRIPTOR_COUNT.load(Ordering::Relaxed));

    let mut av = retro_system_av_info::default();
    retro_get_system_av_info(&mut av);
    assert_eq!(256, av.geometry.base_width);
    assert_eq!(224, av.geometry.base_height);
    assert!(av.timing.fps > 60.0);
    assert_eq!(44_100.0, av.timing.sample_rate);

    for _ in 0..10 {
        retro_run();
    }
    assert_eq!(10, VIDEO_CALLS.load(Ordering::Relaxed));
    assert!(AUDIO_FRAMES.load(Ordering::Relaxed) > 0);
    assert_eq!(256, LAST_WIDTH.load(Ordering::Relaxed));
    assert_eq!(224, LAST_HEIGHT.load(Ordering::Relaxed));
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
    assert_eq!(16, FALLBACK_V1_COUNT.load(Ordering::Relaxed));

    // Version 0 / unsupported version query: registers via SET_VARIABLES only.
    retro_set_environment(Some(env_legacy_only));
    assert_eq!(16, FALLBACK_LEGACY_COUNT.load(Ordering::Relaxed));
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
                    var.value = c"0".as_ptr();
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

    // yukines_overscan_v = "0" yields full 240-line output (default is 224).
    assert_eq!(256, LAST_WIDTH.load(Ordering::Relaxed));
    assert_eq!(240, LAST_HEIGHT.load(Ordering::Relaxed));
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
            if unsafe { CStr::from_ptr(variable.key) } == c"yukines_overscan_h" {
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
