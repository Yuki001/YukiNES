use std::ffi::{c_void, CStr, CString};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use yukines_bridge::{ConsoleKind, MediaKind};

use crate::options_data::{OptionLocale, CATEGORIES, OPTIONS};
use crate::sys::*;

const LEGACY_OVERSCAN_H_KEY: &CStr = c"yukines_overscan_h";
const LEGACY_OVERSCAN_V_KEY: &CStr = c"yukines_overscan_v";
const LEGACY_FOURSCORE_KEY: &CStr = c"yukines_fourscore";

const DYNAMIC_KEYS: [&CStr; 20] = [
    c"yukines_game_genie",
    c"yukines_fds_write_protect",
    c"yukines_fds_auto_insert",
    c"yukines_floppy_boot",
    c"yukines_floppy_write_protect",
    c"yukines_composite_merge_fields",
    c"yukines_composite_sharpness",
    c"yukines_composite_artifacts",
    c"yukines_composite_bleed",
    c"yukines_composite_fringing",
    c"yukines_composite_resolution",
    c"yukines_stereo_delay_ms",
    c"yukines_epsm_volume",
    c"yukines_clean_n163",
    c"yukines_nsf_duration",
    c"yukines_nsf_fade",
    c"yukines_nsf_silence",
    c"yukines_vt03_palette_style",
    c"yukines_vt32_remove_blueish_cast",
    c"yukines_vt369_sound_mode",
];

/// Tracks whether the display callback read a variable via `GET_VARIABLE`, which
/// clears `GET_VARIABLE_UPDATE` on frontends that do not preserve that flag.
static OPTIONS_DIRTY_FROM_DISPLAY: AtomicBool = AtomicBool::new(false);

static DISPLAY_STATE: Mutex<DisplaySyncState> = Mutex::new(DisplaySyncState::new());

#[derive(Clone, Copy)]
pub struct AudioDisplay {
    pub stereo: bool,
    pub expansion: bool,
    pub n163: bool,
}

#[derive(Clone, Copy)]
pub struct CompositeDisplay {
    pub supported: bool,
    pub active: bool,
    pub merge: bool,
}

struct DisplaySyncState {
    environment: retro_environment_t,
    media: MediaKind,
    console: Option<ConsoleKind>,
    floppy: bool,
    audio: AudioDisplay,
    composite: CompositeDisplay,
    last: Option<[bool; DYNAMIC_KEYS.len()]>,
    generation: u64,
    pending_sync: bool,
    pending_force_all: bool,
    pending_read_options: bool,
    pending_mark_dirty: bool,
    in_progress: bool,
}

impl DisplaySyncState {
    const fn new() -> Self {
        Self {
            environment: None,
            media: MediaKind::None,
            console: None,
            floppy: false,
            audio: AudioDisplay { stereo: false, expansion: true, n163: false },
            composite: CompositeDisplay {
                supported: true,
                active: false,
                merge: false,
            },
            last: None,
            generation: 0,
            pending_sync: false,
            pending_force_all: false,
            pending_read_options: false,
            pending_mark_dirty: false,
            in_progress: false,
        }
    }
}

/// Panic-safety guard; normal exits clear `in_progress` atomically inside the
/// final retry check critical section so no concurrent update can slip in.
struct InProgressPanicGuard {
    active: bool,
}

impl InProgressPanicGuard {
    fn disarm(&mut self) {
        self.active = false;
    }
}

impl Drop for InProgressPanicGuard {
    fn drop(&mut self) {
        if self.active {
            let mut state = DISPLAY_STATE
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            state.in_progress = false;
        }
    }
}

pub fn set_display_environment(environment: retro_environment_t) {
    let mut state = DISPLAY_STATE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    state.environment = environment;
    state.last = None;
    state.generation = state.generation.wrapping_add(1);
    state.pending_force_all = true;
}

pub fn update_display_context(
    environment: retro_environment_t,
    media: MediaKind,
    console: Option<ConsoleKind>,
    floppy: bool,
    audio: AudioDisplay,
    composite: CompositeDisplay,
    reset_cache: bool,
) {
    let mut state = DISPLAY_STATE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    state.environment = environment;
    state.media = media;
    state.console = console;
    state.floppy = floppy;
    state.audio = audio;
    state.composite = composite;
    state.generation = state.generation.wrapping_add(1);
    state.pending_sync = true;
    if reset_cache {
        state.last = None;
        state.pending_force_all = true;
    }
}

/// Defers a display callback invoked while `CORE` is held on the current thread.
/// No frontend environment callbacks are executed until `CORE` is released and
/// [`drain_pending_display`] runs.
pub fn defer_display_refresh() {
    let mut state = DISPLAY_STATE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    state.pending_sync = true;
    state.pending_read_options = true;
    state.pending_mark_dirty = true;
}

/// Runs a display sync only if a deferred or context-updated refresh is queued.
pub fn drain_pending_display() {
    let needs_sync = {
        let state = DISPLAY_STATE
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        !state.in_progress
            && state.environment.is_some()
            && (state.pending_sync || state.pending_force_all || state.pending_read_options)
    };
    if needs_sync {
        sync_option_display(false, false, false);
    }
}

pub fn reset_display_state() {
    let mut state = DISPLAY_STATE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    *state = DisplaySyncState::new();
    OPTIONS_DIRTY_FROM_DISPLAY.store(false, Ordering::Release);
}

pub fn take_dirty_from_display() -> bool {
    OPTIONS_DIRTY_FROM_DISPLAY.swap(false, Ordering::AcqRel)
}

/// Computes and pushes dynamic option visibility to the frontend without holding
/// any lock during frontend environment callbacks. Safe against synchronous
/// re-entry, overlapping context transitions (e.g. unload during `GET_VARIABLE`),
/// and never acquires `CORE`.
pub fn sync_option_display(
    force_all: bool,
    read_options_from_env: bool,
    mark_dirty: bool,
) -> bool {
    let (mut cur_force, mut cur_read_options, mut cur_mark_dirty) = {
        let mut state = DISPLAY_STATE
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if state.in_progress {
            if force_all {
                state.pending_force_all = true;
            }
            return false;
        }
        if state.environment.is_none() {
            return false;
        }
        state.in_progress = true;
        let f = force_all || state.pending_force_all;
        let r = read_options_from_env || state.pending_read_options;
        let d = mark_dirty || state.pending_mark_dirty;
        state.pending_sync = false;
        state.pending_force_all = false;
        state.pending_read_options = false;
        state.pending_mark_dirty = false;
        (f, r, d)
    };
    let mut guard = InProgressPanicGuard { active: true };
    let mut any_changed = false;

    loop {
        let (
            snapped_gen,
            environment,
            media,
            console,
            floppy,
            audio,
            composite_supported_ctx,
            composite_active_fallback,
            composite_merge_fallback,
            effective_force,
        ) = {
            let mut state = DISPLAY_STATE
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let Some(env) = state.environment else {
                state.in_progress = false;
                guard.disarm();
                break;
            };
            let force = cur_force || state.pending_force_all;
            state.pending_force_all = false;
            (
                state.generation,
                env,
                state.media,
                state.console,
                state.floppy,
                state.audio,
                state.composite.supported,
                state.composite.active,
                state.composite.merge,
                force,
            )
        };
        cur_force = false;

        let (stereo_enabled, composite_active_enabled, composite_merge_enabled, expansion_enabled) =
            if cur_read_options {
                if cur_mark_dirty {
                    OPTIONS_DIRTY_FROM_DISPLAY.store(true, Ordering::Release);
                }
                let stereo = variable(Some(environment), c"yukines_audio_stereo")
                    .map_or(audio.stereo, |value| value == "enabled");
                let comp_var = variable(Some(environment), c"yukines_composite_video");
                let comp_active = comp_var.as_deref().map_or(composite_active_fallback, |value| {
                    matches!(
                        value,
                        "auto" | "ntsc_composite" | "ntsc_svideo" | "pal_composite"
                    )
                });
                let comp_merge = comp_var.as_deref().map_or(composite_merge_fallback, |value| {
                    matches!(value, "auto" | "ntsc_composite" | "pal_composite")
                });
                let expansion = variable(Some(environment), c"yukines_expansion_audio")
                    .map_or(audio.expansion, |value| value != "disabled");
                (stereo, comp_active, comp_merge, expansion)
            } else {
                (
                    audio.stereo,
                    composite_active_fallback,
                    composite_merge_fallback,
                    audio.expansion,
                )
            };

        let composite_supported = composite_supported_ctx
            && !matches!(media, MediaKind::Nsf)
            && !matches!(
                console,
                Some(ConsoleKind::VsSystem | ConsoleKind::PlayChoice10)
            )
            && !console.is_some_and(ConsoleKind::is_vt);
        let composite_active_visible = composite_supported && composite_active_enabled;
        let composite_merge_visible = composite_supported && composite_merge_enabled;

        let desired = [
            !matches!(media, MediaKind::Fds | MediaKind::Nsf | MediaKind::StudyBox)
                && console != Some(ConsoleKind::VsSystem)
                && !console.is_some_and(ConsoleKind::is_vt),
            media == MediaKind::Fds,
            media == MediaKind::Fds,
            floppy || media == MediaKind::None,
            floppy,
            composite_merge_visible,
            composite_active_visible,
            composite_merge_visible,
            composite_active_visible,
            composite_active_visible,
            composite_active_visible,
            stereo_enabled,
            expansion_enabled && console == Some(ConsoleKind::Epsm),
            expansion_enabled && audio.n163,
            media == MediaKind::Nsf,
            media == MediaKind::Nsf,
            media == MediaKind::Nsf,
            matches!(console, Some(ConsoleKind::Vt03 | ConsoleKind::Vt09)),
            console == Some(ConsoleKind::Vt32),
            console == Some(ConsoleKind::Vt369),
        ];

        let mut updates = [None; DYNAMIC_KEYS.len()];
        let mut stale = false;
        {
            let mut state = DISPLAY_STATE
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if state.generation != snapped_gen {
                stale = true;
            } else {
                let previous = state.last;
                for (index, (&key, &visible)) in
                    DYNAMIC_KEYS.iter().zip(desired.iter()).enumerate()
                {
                    let differs = previous.is_none_or(|prev| prev[index] != visible);
                    if effective_force || differs {
                        updates[index] = Some((key, visible));
                    }
                    if differs {
                        any_changed = true;
                    }
                }
                state.last = Some(desired);
            }
        }
        if stale {
            // A concurrent load/unload/env update arrived while querying the frontend;
            // discard stale results and immediately resync with the latest context.
            cur_read_options = false;
            cur_mark_dirty = false;
            continue;
        }

        for (key, visible) in updates.into_iter().flatten() {
            let mut display = retro_core_option_display {
                key: key.as_ptr(),
                visible,
            };
            unsafe {
                environment(
                    RETRO_ENVIRONMENT_SET_CORE_OPTIONS_DISPLAY,
                    (&mut display as *mut retro_core_option_display).cast::<c_void>(),
                );
            }
        }

        // Check for concurrent transitions and clear `in_progress` inside the
        // same critical section so no update can slip between check and exit.
        let retry = {
            let mut state = DISPLAY_STATE
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if state.generation != snapped_gen
                || state.pending_sync
                || state.pending_force_all
                || state.pending_read_options
            {
                cur_read_options = state.pending_read_options;
                cur_mark_dirty = state.pending_mark_dirty;
                state.pending_sync = false;
                state.pending_read_options = false;
                state.pending_mark_dirty = false;
                true
            } else {
                state.in_progress = false;
                guard.disarm();
                false
            }
        };
        if retry {
            continue;
        }
        break;
    }

    any_changed
}

#[derive(Clone, Debug)]
pub struct CoreOptions {
    // System
    pub region: String,
    pub overclock_before_nmi: i32,
    pub overclock: i32,
    pub game_genie: bool,
    pub fds_write_protect: bool,
    pub fds_auto_insert: bool,
    pub floppy_boot: String,
    pub floppy_protect: Option<bool>,
    pub initial_ram: String,
    pub power_up_alignment: String,
    // Video
    pub palette: String,
    pub composite_video: String,
    pub composite_merge_fields: bool,
    pub color_settings: yukines_bridge::VideoColorSettings,
    pub aspect_ratio: String,
    pub unlimited_sprites: bool,
    pub adaptive_sprite_limit: bool,
    pub overscan_top: usize,
    pub overscan_bottom: usize,
    pub overscan_left: usize,
    pub overscan_right: usize,
    // Audio
    pub profile: usize,
    pub reduce_dmc_popping: bool,
    pub silence_triangle_high_freq: bool,
    pub clean_n163: bool,
    pub nsf_playback: yukines_bridge::NsfPlayback,
    pub stereo: bool,
    pub stereo_delay_ms: i32,
    pub expansion_audio: bool,
    pub epsm_volume: i32,
    pub swap_duty_cycles: bool,
    pub reverse_dmc_bits: bool,
    // Input
    pub controller_mode: String,
    pub expansion_device: String,
    pub turbo_period: u32,
    pub allow_opposite_directions: bool,
    // VT / OneBus
    pub vt03_palette_style: String,
    pub vt32_remove_blueish_cast: bool,
    pub vt369_sound_mode: String,
}

impl Default for CoreOptions {
    fn default() -> Self {
        Self {
            region: "auto".to_string(),
            overclock_before_nmi: 0,
            overclock: 0,
            game_genie: false,
            fds_write_protect: false,
            fds_auto_insert: false,
            floppy_boot: "auto".to_string(),
            floppy_protect: None,
            initial_ram: "00".to_string(),
            power_up_alignment: "default".to_string(),
            palette: "default".to_string(),
            composite_video: "off".to_string(),
            composite_merge_fields: false,
            color_settings: yukines_bridge::VideoColorSettings::default(),
            aspect_ratio: "4:3".to_string(),
            unlimited_sprites: false,
            adaptive_sprite_limit: false,
            overscan_top: 8,
            overscan_bottom: 8,
            overscan_left: 0,
            overscan_right: 0,
            profile: 0,
            reduce_dmc_popping: false,
            silence_triangle_high_freq: true,
            clean_n163: true,
            nsf_playback: yukines_bridge::NsfPlayback::default(),
            stereo: false,
            stereo_delay_ms: 15,
            expansion_audio: true,
            epsm_volume: 100,
            swap_duty_cycles: false,
            reverse_dmc_bits: false,
            controller_mode: "auto".to_string(),
            expansion_device: "auto".to_string(),
            turbo_period: 4,
            allow_opposite_directions: false,
            vt03_palette_style: "ntsc".to_string(),
            vt32_remove_blueish_cast: true,
            vt369_sound_mode: "lle".to_string(),
        }
    }
}

impl CoreOptions {
    pub fn read(environment: retro_environment_t) -> Self {
        let mut options = Self::default();
        let mut saw_top = false;
        let mut saw_bottom = false;
        let mut saw_left = false;
        let mut saw_right = false;
        let mut saw_controller_mode = false;

        for spec in OPTIONS {
            let Some(value) = variable(environment, spec.key) else {
                continue;
            };
            match spec.key.to_bytes() {
                b"yukines_region" => options.region = value,
                b"yukines_overclock_before_nmi" => {
                    options.overclock_before_nmi = value.parse().unwrap_or(0);
                }
                b"yukines_overclock" => options.overclock = value.parse().unwrap_or(0),
                b"yukines_game_genie" => options.game_genie = value == "enabled",
                b"yukines_fds_write_protect" => options.fds_write_protect = value == "enabled",
                b"yukines_fds_auto_insert" => options.fds_auto_insert = value == "enabled",
                b"yukines_floppy_boot" => options.floppy_boot = value,
                b"yukines_floppy_write_protect" => {
                    options.floppy_protect = match value.as_str() {
                        "enabled" => Some(true),
                        "disabled" => Some(false),
                        _ => None,
                    };
                }
                b"yukines_initial_ram" => options.initial_ram = value,
                b"yukines_power_up_alignment" => options.power_up_alignment = value,
                b"yukines_palette" => options.palette = value,
                b"yukines_composite_video" => options.composite_video = value,
                b"yukines_composite_merge_fields" => {
                    options.composite_merge_fields = value == "enabled";
                }
                b"yukines_color_brightness" => {
                    options.color_settings.brightness = value.parse().unwrap_or(0);
                }
                b"yukines_color_contrast" => {
                    options.color_settings.contrast = value.parse().unwrap_or(0);
                }
                b"yukines_color_hue" => {
                    options.color_settings.hue = value.parse().unwrap_or(0);
                }
                b"yukines_color_saturation" => {
                    options.color_settings.saturation = value.parse().unwrap_or(0);
                }
                b"yukines_color_gamma" => {
                    options.color_settings.gamma = value.parse().unwrap_or(0);
                }
                b"yukines_composite_sharpness" => {
                    options.color_settings.sharpness = value.parse().unwrap_or(0);
                }
                b"yukines_composite_artifacts" => {
                    options.color_settings.artifacts = value.parse().unwrap_or(0);
                }
                b"yukines_composite_bleed" => {
                    options.color_settings.bleed = value.parse().unwrap_or(0);
                }
                b"yukines_composite_fringing" => {
                    options.color_settings.fringing = value.parse().unwrap_or(0);
                }
                b"yukines_composite_resolution" => {
                    options.color_settings.resolution = value.parse().unwrap_or(0);
                }
                b"yukines_aspect_ratio" => options.aspect_ratio = value,
                b"yukines_unlimited_sprites" => {
                    options.unlimited_sprites = matches!(value.as_str(), "enabled" | "adaptive");
                    options.adaptive_sprite_limit = value == "adaptive";
                }
                b"yukines_overscan_top" => {
                    options.overscan_top = value.parse().unwrap_or(8);
                    saw_top = true;
                }
                b"yukines_overscan_bottom" => {
                    options.overscan_bottom = value.parse().unwrap_or(8);
                    saw_bottom = true;
                }
                b"yukines_overscan_left" => {
                    options.overscan_left = value.parse().unwrap_or(0);
                    saw_left = true;
                }
                b"yukines_overscan_right" => {
                    options.overscan_right = value.parse().unwrap_or(0);
                    saw_right = true;
                }
                b"yukines_audio_profile" => {
                    options.profile = yukines_bridge::audio_profile::PROFILES
                        .iter().position(|profile| profile.label == value).unwrap_or(0);
                }
                b"yukines_reduce_dmc_popping" => options.reduce_dmc_popping = value == "enabled",
                b"yukines_silence_triangle_high_freq" => options.silence_triangle_high_freq = value != "disabled",
                b"yukines_clean_n163" => options.clean_n163 = value != "disabled",
                b"yukines_nsf_duration" => {
                    options.nsf_playback.duration_ms = value.parse::<u32>().unwrap_or(180).min(3600) * 1000;
                }
                b"yukines_nsf_fade" => {
                    options.nsf_playback.fade_ms = value.parse::<u32>().unwrap_or(5).min(60) * 1000;
                }
                b"yukines_nsf_silence" => {
                    options.nsf_playback.silence_ms = value.parse::<u32>().unwrap_or(5).min(60) * 1000;
                }
                b"yukines_audio_stereo" => options.stereo = value == "enabled",
                b"yukines_stereo_delay_ms" => {
                    options.stereo_delay_ms = value.parse().unwrap_or(15);
                }
                b"yukines_expansion_audio" => options.expansion_audio = value != "disabled",
                b"yukines_epsm_volume" => options.epsm_volume = value.parse().unwrap_or(100),
                b"yukines_swap_duty_cycles" => options.swap_duty_cycles = value == "enabled",
                b"yukines_reverse_dmc_bits" => options.reverse_dmc_bits = value == "enabled",
                b"yukines_controller_mode" => {
                    options.controller_mode = value;
                    saw_controller_mode = true;
                }
                b"yukines_expansion_device" => options.expansion_device = value,
                b"yukines_turbo_period" => options.turbo_period = value.parse().unwrap_or(4),
                b"yukines_allow_opposite_directions" => {
                    options.allow_opposite_directions = value == "enabled";
                }
                b"yukines_vt03_palette_style" => options.vt03_palette_style = value,
                b"yukines_vt32_remove_blueish_cast" => {
                    options.vt32_remove_blueish_cast = value != "disabled";
                }
                b"yukines_vt369_sound_mode" => options.vt369_sound_mode = value,
                _ => {}
            }
        }

        // Best-effort fallbacks for frontends that expose unregistered legacy keys.
        if !saw_top || !saw_bottom {
            if let Some(legacy_v) = variable(environment, LEGACY_OVERSCAN_V_KEY) {
                if let Ok(px) = legacy_v.parse::<usize>() {
                    if !saw_top {
                        options.overscan_top = px;
                    }
                    if !saw_bottom {
                        options.overscan_bottom = px;
                    }
                }
            }
        }
        if !saw_left || !saw_right {
            if let Some(legacy_h) = variable(environment, LEGACY_OVERSCAN_H_KEY) {
                if let Ok(px) = legacy_h.parse::<usize>() {
                    if !saw_left {
                        options.overscan_left = px;
                    }
                    if !saw_right {
                        options.overscan_right = px;
                    }
                }
            }
        }
        if !saw_controller_mode {
            if let Some(legacy_fs) = variable(environment, LEGACY_FOURSCORE_KEY) {
                options.controller_mode = match legacy_fs.as_str() {
                    "enabled" => "fourscore".to_string(),
                    "disabled" => "nes".to_string(),
                    _ => "auto".to_string(),
                };
            }
        }

        options.overclock_before_nmi = options.overclock_before_nmi.clamp(0, 1000);
        options.overclock = options.overclock.clamp(0, 1000);
        options.color_settings = options.color_settings.clamped();
        options.overscan_top = options.overscan_top.min(16);
        options.overscan_bottom = options.overscan_bottom.min(16);
        options.overscan_left = options.overscan_left.min(16);
        options.overscan_right = options.overscan_right.min(16);
        options.stereo_delay_ms = options.stereo_delay_ms.clamp(0, 100);
        options.epsm_volume = options.epsm_volume.clamp(0, 200);
        options.turbo_period = options.turbo_period.max(2);
        options
    }
}

fn variable(environment: retro_environment_t, key: &'static CStr) -> Option<String> {
    let environment = environment?;
    let mut variable = retro_variable {
        key: key.as_ptr(),
        value: std::ptr::null(),
    };
    let present = unsafe {
        environment(
            RETRO_ENVIRONMENT_GET_VARIABLE,
            (&mut variable as *mut retro_variable).cast::<c_void>(),
        )
    };
    if !present || variable.value.is_null() {
        return None;
    }
    Some(
        unsafe { CStr::from_ptr(variable.value) }
            .to_string_lossy()
            .into_owned(),
    )
}

fn query_locale(environment: unsafe extern "C" fn(u32, *mut c_void) -> bool) -> OptionLocale {
    let mut language: u32 = RETRO_LANGUAGE_ENGLISH;
    let ok = unsafe {
        environment(
            RETRO_ENVIRONMENT_GET_LANGUAGE,
            (&mut language as *mut u32).cast::<c_void>(),
        )
    };
    if !ok {
        return OptionLocale::En;
    }
    match language {
        RETRO_LANGUAGE_CHINESE_SIMPLIFIED => OptionLocale::ZhCn,
        RETRO_LANGUAGE_JAPANESE => OptionLocale::Ja,
        _ => OptionLocale::En,
    }
}

pub fn register(environment: retro_environment_t) {
    let Some(environment) = environment else {
        return;
    };
    let mut version: u32 = 0;
    let has_version = unsafe {
        environment(
            RETRO_ENVIRONMENT_GET_CORE_OPTIONS_VERSION,
            (&mut version as *mut u32).cast::<c_void>(),
        )
    };
    if !has_version {
        version = 0;
    }

    let locale = query_locale(environment);
    let mut categories_us = build_categories(OptionLocale::En);
    let mut definitions_v2_us = build_definitions_v2(OptionLocale::En);

    if version >= 2 {
        let mut options_us = retro_core_options_v2 {
            categories: categories_us.as_mut_ptr(),
            definitions: definitions_v2_us.as_mut_ptr(),
        };
        if locale != OptionLocale::En {
            let mut categories_local = build_categories(locale);
            let mut definitions_v2_local = build_definitions_v2(locale);
            let mut options_local = retro_core_options_v2 {
                categories: categories_local.as_mut_ptr(),
                definitions: definitions_v2_local.as_mut_ptr(),
            };
            let mut intl = retro_core_options_v2_intl {
                us: &mut options_us,
                local: &mut options_local,
            };
            // Per libretro.h, a `false` return only means categories are
            // disabled/unsupported while the options themselves are registered.
            unsafe {
                environment(
                    RETRO_ENVIRONMENT_SET_CORE_OPTIONS_V2_INTL,
                    (&mut intl as *mut retro_core_options_v2_intl).cast::<c_void>(),
                );
            }
        } else {
            unsafe {
                environment(
                    RETRO_ENVIRONMENT_SET_CORE_OPTIONS_V2,
                    (&mut options_us as *mut retro_core_options_v2).cast::<c_void>(),
                );
            }
        }
        return;
    }

    if version >= 1 {
        let mut definitions_v1_us = build_definitions_v1(&definitions_v2_us);
        if locale != OptionLocale::En {
            let definitions_v2_local = build_definitions_v2(locale);
            let mut definitions_v1_local = build_definitions_v1(&definitions_v2_local);
            let mut intl = retro_core_options_intl {
                us: definitions_v1_us.as_mut_ptr(),
                local: definitions_v1_local.as_mut_ptr(),
            };
            unsafe {
                environment(
                    RETRO_ENVIRONMENT_SET_CORE_OPTIONS_INTL,
                    (&mut intl as *mut retro_core_options_intl).cast::<c_void>(),
                );
            }
        } else {
            unsafe {
                environment(
                    RETRO_ENVIRONMENT_SET_CORE_OPTIONS,
                    definitions_v1_us.as_mut_ptr().cast::<c_void>(),
                );
            }
        }
        return;
    }

    register_legacy_variables(environment, &definitions_v2_us);
}

fn register_legacy_variables(
    environment: unsafe extern "C" fn(u32, *mut c_void) -> bool,
    definitions: &[retro_core_option_v2_definition],
) {
    let mut strings = Vec::with_capacity(definitions.len());
    for definition in definitions {
        if definition.key.is_null() {
            break;
        }
        let key = unsafe { CStr::from_ptr(definition.key) };
        let desc = unsafe { CStr::from_ptr(definition.desc) }
            .to_string_lossy()
            .into_owned();
        let default = unsafe { CStr::from_ptr(definition.default_value) }
            .to_string_lossy()
            .into_owned();
        let mut values = vec![default.clone()];
        for value in &definition.values {
            if value.value.is_null() {
                break;
            }
            let value = unsafe { CStr::from_ptr(value.value) }
                .to_string_lossy()
                .into_owned();
            if value != default {
                values.push(value);
            }
        }
        strings.push((
            key.to_owned(),
            CString::new(format!("{desc}; {}", values.join("|"))).unwrap_or_default(),
        ));
    }
    let mut variables: Vec<retro_variable> = strings
        .iter()
        .map(|(key, value)| retro_variable {
            key: key.as_ptr(),
            value: value.as_ptr(),
        })
        .collect();
    variables.push(retro_variable {
        key: std::ptr::null(),
        value: std::ptr::null(),
    });
    unsafe {
        environment(
            RETRO_ENVIRONMENT_SET_VARIABLES,
            variables.as_mut_ptr().cast::<c_void>(),
        );
    }
}

fn build_categories(locale: OptionLocale) -> Vec<retro_core_option_v2_category> {
    let mut out = Vec::with_capacity(CATEGORIES.len() + 1);
    for cat in CATEGORIES {
        out.push(retro_core_option_v2_category {
            key: cat.key.as_ptr(),
            desc: cat.desc.get(locale).as_ptr(),
            info: cat.info.get(locale).as_ptr(),
        });
    }
    out.push(retro_core_option_v2_category {
        key: std::ptr::null(),
        desc: std::ptr::null(),
        info: std::ptr::null(),
    });
    out
}

fn build_definitions_v2(locale: OptionLocale) -> Vec<retro_core_option_v2_definition> {
    let mut out = Vec::with_capacity(OPTIONS.len() + 1);
    for spec in OPTIONS {
        let mut raw_values = [empty_option_value(); RETRO_NUM_CORE_OPTION_VALUES_MAX];
        for (target, val) in raw_values.iter_mut().zip(spec.values.iter()) {
            *target = retro_core_option_value {
                value: val.value.as_ptr(),
                label: val.label.get(locale).as_ptr(),
            };
        }
        let desc = spec.desc.get(locale).as_ptr();
        let info = spec.info.get(locale).as_ptr();
        out.push(retro_core_option_v2_definition {
            key: spec.key.as_ptr(),
            desc,
            desc_categorized: desc,
            info,
            info_categorized: info,
            category_key: spec.category_key.as_ptr(),
            values: raw_values,
            default_value: spec.default_value.as_ptr(),
        });
    }
    out.push(empty_definition_v2());
    out
}

fn build_definitions_v1(
    definitions: &[retro_core_option_v2_definition],
) -> Vec<retro_core_option_definition> {
    let mut out = Vec::with_capacity(definitions.len());
    for def in definitions {
        if def.key.is_null() {
            break;
        }
        out.push(retro_core_option_definition {
            key: def.key,
            desc: def.desc,
            info: def.info,
            values: def.values,
            default_value: def.default_value,
        });
    }
    out.push(retro_core_option_definition {
        key: std::ptr::null(),
        desc: std::ptr::null(),
        info: std::ptr::null(),
        values: [empty_option_value(); RETRO_NUM_CORE_OPTION_VALUES_MAX],
        default_value: std::ptr::null(),
    });
    out
}

fn empty_option_value() -> retro_core_option_value {
    retro_core_option_value {
        value: std::ptr::null(),
        label: std::ptr::null(),
    }
}

fn empty_definition_v2() -> retro_core_option_v2_definition {
    retro_core_option_v2_definition {
        key: std::ptr::null(),
        desc: std::ptr::null(),
        desc_categorized: std::ptr::null(),
        info: std::ptr::null(),
        info_categorized: std::ptr::null(),
        category_key: std::ptr::null(),
        values: [empty_option_value(); RETRO_NUM_CORE_OPTION_VALUES_MAX],
        default_value: std::ptr::null(),
    }
}
