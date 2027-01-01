//! Exercise the ABI with the same state buffers a frontend would retain.
use super::*;
use std::sync::atomic::AtomicU64;

#[derive(Clone, Copy, Debug)]
struct Window {
    start: usize,
    len: usize,
    flags: u64,
    ptr: usize,
}

static MAP: Mutex<Vec<Window>> = Mutex::new(Vec::new());
static FRAME: AtomicU32 = AtomicU32::new(0);
static VIDEO: AtomicU64 = AtomicU64::new(0);
static AUDIO: Mutex<Vec<i16>> = Mutex::new(Vec::new());
static PROFILE: AtomicUsize = AtomicUsize::new(0);

unsafe extern "C" fn frontend(cmd: u32, data: *mut c_void) -> bool {
    match cmd {
        RETRO_ENVIRONMENT_SET_MEMORY_MAPS if !data.is_null() => {
            let map = unsafe { &*data.cast::<retro_memory_map>() };
            if map.descriptors.is_null() || map.num_descriptors > 16 {
                return false;
            }
            let mut windows = MAP.lock().unwrap();
            windows.clear();
            for i in 0..map.num_descriptors as usize {
                let d = unsafe { &*map.descriptors.add(i) };
                record_error(d.addrspace.is_null() && d.select == 0 && d.disconnect == 0);
                record_error(!d.ptr.is_null() && d.len.is_power_of_two() && d.start % d.len == 0);
                if d.start == 0 {
                    // Re-entrant queries must not hold up the environment callback.
                    record_error(retro_get_memory_data(RETRO_MEMORY_SYSTEM_RAM) == d.ptr);
                }
                windows.push(Window {
                    start: d.start,
                    len: d.len,
                    flags: d.flags,
                    ptr: d.ptr as usize + d.offset,
                });
            }
            true
        }
        RETRO_ENVIRONMENT_GET_VARIABLE if !data.is_null() => {
            let var = unsafe { &mut *data.cast::<retro_variable>() };
            if !var.key.is_null() && unsafe { CStr::from_ptr(var.key) } == c"yukines_audio_profile"
            {
                var.value = [c"default", c"rf", c"rp2a03g", c"av", c"twin"]
                    [PROFILE.load(Ordering::Relaxed)]
                .as_ptr();
                return true;
            }
            false
        }
        RETRO_ENVIRONMENT_GET_SYSTEM_DIRECTORY if !data.is_null() => {
            let path = FDS_SYS_DIR.load(Ordering::Relaxed);
            unsafe { *data.cast::<*const c_char>() = path };
            !path.is_null()
        }
        _ => unsafe { environment(cmd, data) },
    }
}

unsafe extern "C" fn pad(port: u32, device: u32, _: u32, id: u32) -> i16 {
    let frame = FRAME.load(Ordering::Relaxed);
    i16::from(
        port == 0
            && device == RETRO_DEVICE_JOYPAD
            && match id {
                RETRO_DEVICE_ID_JOYPAD_X => true,
                RETRO_DEVICE_ID_JOYPAD_B => frame & 2 != 0,
                RETRO_DEVICE_ID_JOYPAD_SELECT => frame & 1 != 0,
                RETRO_DEVICE_ID_JOYPAD_UP => frame % 7 < 3,
                _ => false,
            },
    )
}

unsafe extern "C" fn pixels(data: *const c_void, w: u32, h: u32, pitch: usize) {
    use std::hash::Hasher;
    if data.is_null() || pitch < w as usize * 4 {
        return;
    }
    let mut digest = std::collections::hash_map::DefaultHasher::new();
    for y in 0..h as usize {
        digest.write(unsafe {
            std::slice::from_raw_parts(data.cast::<u8>().add(y * pitch), w as usize * 4)
        });
    }
    VIDEO.store(digest.finish(), Ordering::Relaxed);
}

unsafe extern "C" fn capture(data: *const i16, frames: usize) -> usize {
    if !data.is_null() && frames > 0 {
        AUDIO
            .lock()
            .unwrap()
            .extend_from_slice(unsafe { std::slice::from_raw_parts(data, frames * 2) });
    }
    frames
}

fn start() -> TestSessionGuard<'static> {
    let guard = TestSessionGuard::acquire();
    CALLBACK_ERRORS.store(0, Ordering::Relaxed);
    FDS_SYS_DIR.store(std::ptr::null_mut(), Ordering::Relaxed);
    PROFILE.store(0, Ordering::Relaxed);
    FRAME.store(0, Ordering::Relaxed);
    retro_set_environment(Some(frontend));
    retro_set_input_state(Some(pad));
    retro_set_video_refresh(Some(pixels));
    retro_init();
    guard
}

fn load(rom: &[u8], path: &CStr) -> Vec<Window> {
    MAP.lock().unwrap().clear();
    assert!(retro_load_game(&retro_game_info {
        path: path.as_ptr(),
        data: rom.as_ptr().cast(),
        size: rom.len(),
        meta: std::ptr::null(),
    }));
    assert_eq!(0, CALLBACK_ERRORS.load(Ordering::Relaxed));
    let map = MAP.lock().unwrap().clone();
    assert_eq!(map[0].start, 0);
    assert_eq!(map[0].len, retro_get_memory_size(RETRO_MEMORY_SYSTEM_RAM));
    assert_eq!(map[0].flags, RETRO_MEMDESC_SYSTEM_RAM);
    assert!(map
        .windows(2)
        .all(|pair| pair[0].start + pair[0].len <= pair[1].start));
    map
}

fn save(size: usize) -> Vec<u8> {
    assert_ne!(size, 0);
    assert_eq!(retro_serialize_size(), size);
    let mut buf = vec![0xcd; size];
    assert!(retro_serialize(buf.as_mut_ptr().cast(), size));
    buf
}

fn restore(buf: &[u8]) {
    assert!(retro_unserialize(buf.as_ptr().cast(), buf.len()));
}

fn program(spec: Spec, code: &[u8]) -> Vec<u8> {
    let mut rom = build(spec);
    let end = 16 + spec.prg_banks16k * 16384;
    rom[end - 8192..end - 8192 + code.len()].copy_from_slice(code);
    rom[end - 6..end].copy_from_slice(&[0, 0xe0, 0, 0xe0, 0, 0xe0]);
    rom
}

#[test]
fn cpu_and_cartridge_maps_match_declared_ram_and_battery_boundaries() {
    let _guard = start();
    let sys = RETRO_MEMDESC_SYSTEM_RAM;
    let nv = RETRO_MEMDESC_SAVE_RAM;
    for (prg_ram_byte10, want) in [
        (0, vec![]),
        (7, vec![(0x6000, 8192, sys)]),
        (0x70, vec![(0x6000, 8192, nv)]),
        (0x66, vec![(0x6000, 4096, nv), (0x7000, 4096, sys)]),
    ] {
        let rom = program(
            Spec {
                prg_ram_byte10,
                battery: prg_ram_byte10 >= 16,
                ..Default::default()
            },
            &[0xa9, 0x5a, 0x8d, 0, 0x60, 0x4c, 5, 0xe0],
        );
        let map = load(&rom, c"ram.nes");
        assert_eq!(map[0].len, 2048);
        assert_eq!(
            map[1..]
                .iter()
                .map(|w| (w.start, w.len, w.flags))
                .collect::<Vec<_>>(),
            want
        );
        if prg_ram_byte10 != 0 {
            if prg_ram_byte10 >= 16 {
                assert_eq!(
                    map[1].ptr,
                    retro_get_memory_data(RETRO_MEMORY_SAVE_RAM) as usize
                );
            }
            let before = save(retro_serialize_size());
            retro_run();
            assert_eq!(unsafe { *(map[1].ptr as *const u8) }, 0x5a);
            restore(&before);
            assert_eq!(unsafe { *(map[1].ptr as *const u8) }, 0);
        }
        retro_unload_game();
    }
}

#[test]
fn mmc6_describes_its_internal_kilobyte_instead_of_an_mmc3_window() {
    let _guard = start();
    let rom = program(
        Spec {
            mapper: 4,
            submapper: 1,
            prg_banks16k: 2,
            battery: true,
            prg_ram_byte10: 0x40,
            ..Default::default()
        },
        &[
            0xa9, 0x20, 0x8d, 0, 0x80, 0xa9, 0x30, 0x8d, 1, 0xa0, 0xa9, 0x9b, 0x8d, 0, 0x70, 0x4c,
            15, 0xe0,
        ],
    );
    let map = load(&rom, c"mmc6.nes");
    assert_eq!(map.len(), 2);
    assert_eq!(
        (map[1].start, map[1].len, map[1].flags),
        (0x7000, 1024, RETRO_MEMDESC_SAVE_RAM)
    );
    retro_run();
    assert_eq!(unsafe { *(map[1].ptr as *const u8) }, 0x9b);
}

#[test]
fn mmc5_window_follows_bank_register_and_exram_survives_soft_reset() {
    let _guard = start();
    let mut code = Vec::new();
    for (addr, value) in [
        (0x5102u16, 2),
        (0x5103, 1),
        (0x5104, 2),
        (0x5c00, 0x58),
        (0x5113, 0),
        (0x6000, 0x27),
        (0x5113, 1),
        (0x6000, 0x42),
    ] {
        code.extend([0xa9, value, 0x8d, addr as u8, (addr >> 8) as u8]);
    }
    code.extend([0x4c, code.len() as u8, 0xe0]);
    let rom = program(
        Spec {
            mapper: 5,
            prg_banks16k: 4,
            prg_ram_byte10: 10,
            ..Default::default()
        },
        &code,
    );
    let map = load(&rom, c"banks.nes");
    assert_eq!((map[1].start, map[1].len), (0x5c00, 1024));
    assert_eq!((map[2].start, map[2].len), (0x6000, 8192));
    let bytes = || unsafe { (*(map[1].ptr as *const u8), *(map[2].ptr as *const u8)) };
    retro_run();
    assert_eq!(bytes(), (0x58, 0x42));
    let active = save(retro_serialize_size());
    retro_reset();
    // Only $5117 is restored on reset. The $5113 window stays on page 1.
    assert_eq!(bytes(), (0x58, 0x42));
    restore(&active);
    assert_eq!(bytes(), (0x58, 0x42));
}

#[test]
fn fds_adapter_spans_32k_and_never_aliases_the_bios() {
    let _guard = start();
    let dir = std::env::temp_dir().join(format!("yukines_map_fds_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut bios = vec![0xea; 8192];
    bios[..8].copy_from_slice(&[0xa9, 0x78, 0x8d, 0xff, 0xdf, 0x4c, 5, 0xe0]);
    bios[0x1ffc..0x1ffe].copy_from_slice(&[0, 0xe0]);
    std::fs::write(dir.join("disksys.rom"), bios).unwrap();
    let path = CString::new(dir.to_string_lossy().as_ref()).unwrap();
    FDS_SYS_DIR.store(path.as_ptr().cast_mut(), Ordering::Relaxed);
    let map = load(&two_sided_fds_image(), c"ram.fds");
    FDS_SYS_DIR.store(std::ptr::null_mut(), Ordering::Relaxed);
    std::fs::remove_file(dir.join("disksys.rom")).unwrap();
    std::fs::remove_dir(dir).unwrap();
    assert_eq!(
        map[1..]
            .iter()
            .map(|w| (w.start, w.len))
            .collect::<Vec<_>>(),
        [(0x6000, 8192), (0x8000, 16384), (0xc000, 8192)]
    );
    assert!(map[1..]
        .iter()
        .all(|w| w.flags == RETRO_MEMDESC_SYSTEM_RAM && w.ptr == map[1].ptr + w.start - 0x6000));
    retro_run();
    assert_eq!(unsafe { *((map[3].ptr + 8191) as *const u8) }, 0x78);
}

fn input_rom(mapper: u16) -> Vec<u8> {
    let mut code = vec![0x78];
    if mapper == 30 {
        // Program one Flash page from the fixed bank, including during the
        // first prediction window. This changes the serialized payload size.
        for (addr, byte) in [
            (0xc000u16, 1),
            (0x9555, 0xaa),
            (0xc000, 0),
            (0xaaaa, 0x55),
            (0xc000, 1),
            (0x9555, 0xa0),
            (0xc000, 0),
            (0x8020, 0x5a),
        ] {
            code.extend([0xa9, byte, 0x8d, addr as u8, (addr >> 8) as u8]);
        }
        code.extend([0xad, 0x20, 0x80, 0x85, 0x11]);
    }
    if mapper == 4 {
        code.extend([0xa9, 0x80, 0x8d, 1, 0xa0]);
    }
    let again = code.len() as u8;
    // Sample the pad, publish it to RAM, and vary the backdrop and DAC.
    code.extend([
        0xa9, 1, 0x8d, 0x16, 0x40, 0xa9, 0, 0x8d, 0x16, 0x40, 0xa2, 8, 0x85, 0x30, 0xad, 0x16,
        0x40, 0x4a, 0x66, 0x30, 0xca, 0xd0, 0xf7, 0xa5, 0x30, 0x85, 0x31, 0x8d, 0x11, 0x40, 0x8d,
        0x00, 0x60, 0xa9, 0x3f, 0x8d, 6, 0x20, 0xa9, 0, 0x8d, 6, 0x20, 0xa5, 0x31, 0x8d, 7, 0x20,
        0x4c, again, 0xe0,
    ]);
    if mapper == 425 {
        return yukines_tests::vt_test_rom(0x0a, mapper, 0, &code);
    }
    let mut rom = program(
        Spec {
            mapper,
            prg_banks16k: 2,
            battery: true,
            chr_banks8k: usize::from(mapper != 30),
            prg_ram_byte10: if mapper == 30 { 0 } else { 0x70 },
            ..Default::default()
        },
        &code,
    );
    rom[16 + 0x20] = 0xff;
    rom
}

fn step(frame: u32) {
    VIDEO.store(0, Ordering::Relaxed);
    FRAME.store(frame, Ordering::Relaxed);
    retro_run();
    assert_ne!(VIDEO.load(Ordering::Relaxed), 0);
}

fn memory(id: u32) -> (usize, usize) {
    (
        retro_get_memory_data(id) as usize,
        retro_get_memory_size(id),
    )
}

fn snapshot(id: u32) -> Vec<u8> {
    let (ptr, len) = memory(id);
    if len == 0 {
        return Vec::new();
    }
    assert_ne!(ptr, 0);
    unsafe { std::slice::from_raw_parts(ptr as *const u8, len) }.to_vec()
}

#[test]
fn delayed_inputs_replay_exact_ram_video_and_battery_for_2_4_8_frames() {
    let _guard = start();
    let sys = RETRO_MEMORY_SYSTEM_RAM;
    let nv = RETRO_MEMORY_SAVE_RAM;
    for mapper in [0, 4, 30, 425] {
        let rom = input_rom(mapper);
        let map = load(&rom, c"predict.nes");
        let size = retro_serialize_size();
        let initial = save(size);
        let addresses = (memory(sys), memory(nv));
        assert_eq!(map[0].len, if mapper == 425 { 4096 } else { 2048 });
        assert_eq!(map.len(), if matches!(mapper, 0 | 4) { 2 } else { 1 });
        assert_eq!(addresses.1 .1 == 0, mapper == 425);
        let baseline: Vec<_> = (0..48)
            .map(|frame| {
                step(frame);
                assert_eq!(size, retro_serialize_size());
                (snapshot(sys), VIDEO.load(Ordering::Relaxed), snapshot(nv))
            })
            .collect();
        assert!(
            baseline
                .windows(2)
                .any(|pair| pair[0].0[0x31] != pair[1].0[0x31]),
            "mapper {mapper} ignored the pad"
        );
        if mapper == 30 {
            assert_eq!(baseline[0].0[0x11], 0x5a);
        }
        if matches!(mapper, 0 | 4) {
            assert!(baseline.windows(2).any(|pair| pair[0].2 != pair[1].2));
        }
        for delay in [2, 4, 8] {
            restore(&initial);
            for start in (0..baseline.len()).step_by(delay) {
                let previous = save(size);
                for f in start..start + delay {
                    step(f as u32 ^ 3);
                    assert_eq!(size, retro_serialize_size());
                }
                assert_ne!(snapshot(sys)[0x31], baseline[start + delay - 1].0[0x31]);
                restore(&previous);
                for (i, (ram, video, battery)) in
                    baseline.iter().enumerate().skip(start).take(delay)
                {
                    step(i as u32);
                    let label = format!("mapper={mapper}, delay={delay}, frame={i}");
                    assert_eq!(addresses, (memory(sys), memory(nv)), "{label}");
                    assert!(snapshot(sys) == *ram, "RAM {label}");
                    assert_eq!(*video, VIDEO.load(Ordering::Relaxed), "video {label}");
                    assert!(snapshot(nv) == *battery, "battery {label}");
                }
                save(size);
            }
        }
        retro_unload_game();
    }
}

#[test]
fn frontend_trailer_validates_bounds_and_old_machine_states_still_load() {
    let _guard = start();
    let rom = input_rom(0);
    load(&rom, c"compat.nes");
    step(2);
    let mut state = save(retro_serialize_size());
    let tail = state.len() - 28;
    let len = u32::from_le_bytes(state[tail..tail + 4].try_into().unwrap()) as usize;
    let ram = snapshot(RETRO_MEMORY_SYSTEM_RAM);
    step(4);
    assert_ne!(snapshot(RETRO_MEMORY_SYSTEM_RAM)[0x31], ram[0x31]);
    restore(&state[..len]);
    assert_eq!(snapshot(RETRO_MEMORY_SYSTEM_RAM), ram);
    state.resize(state.len() + 128, 0);
    restore(&state);
    state[tail..tail + 4].fill(255);
    assert!(!retro_unserialize(state.as_ptr().cast(), state.len()));
    assert_eq!(snapshot(RETRO_MEMORY_SYSTEM_RAM), ram);
}

#[test]
fn audio_profiles_filter_the_actual_frontend_pcm() {
    let _guard = start();
    let rom = input_rom(0);
    retro_set_audio_sample_batch(Some(capture));
    let mut reference = Vec::new();
    for (i, profile) in yukines_bridge::audio_profile::PROFILES.iter().enumerate() {
        PROFILE.store(i, Ordering::Relaxed);
        load(&rom, c"audio.nes");
        AUDIO.lock().unwrap().clear();
        for f in 0..6 {
            step(f);
        }
        let pcm = std::mem::take(&mut *AUDIO.lock().unwrap());
        assert!(pcm.iter().any(|s| *s != 0));
        if i == 0 {
            reference = pcm;
        } else {
            assert_eq!(reference.len(), pcm.len());
            assert_ne!(reference, pcm);
            let k = yukines_bridge::audio_profile::low_pass(profile.cutoff as f32, 48000.0);
            let mut states = [0.0; 2];
            for (pos, (&original, filtered)) in reference.iter().zip(pcm).enumerate() {
                let s = &mut states[pos % 2];
                *s += k * (f32::from(original) - *s);
                assert_eq!(s.round() as i16, filtered, "{} sample {pos}", profile.label);
            }
        }
        retro_unload_game();
    }
    retro_set_audio_sample_batch(None);
}
