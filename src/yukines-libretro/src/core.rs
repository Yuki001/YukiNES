use std::collections::BTreeMap;
use std::ffi::{c_void, CStr, CString};

use yukines_bridge::config::PortDevice;
use yukines_bridge::{
    tools, ExpansionDevice, HostSession, MediaKind, Vt03PaletteStyle, Vt369SoundMode,
};
use yukines_core::input::ControllerMode;
use yukines_core::ppu::Palette;
use yukines_core::rom::Cheat;
use yukines_core::Machine;

use crate::options::CoreOptions;
use crate::sys::*;

pub const DEFAULT_SAMPLE_RATE: i32 = 48_000;
/// Headroom reserved above the initial save-state size so dynamic peripheral
/// buffers (e.g. 8 KiB Turbo File + 512 B Battle Box + protocol state) fit
/// within the load-time `retro_serialize_size()` contract.
const SERIALIZE_HEADROOM_BYTES: usize = 24 * 1024;

pub enum PendingMessage {
    Log {
        level: u32,
        text: String,
    },
    Osd {
        level: u32,
        duration_ms: u32,
        priority: u32,
        text: String,
    },
}

pub struct PendingFrontendEvents {
    pub callbacks: Callbacks,
    pub messages: Vec<PendingMessage>,
    pub descriptors: Option<Vec<(u32, u32, &'static CStr)>>,
}

impl PendingFrontendEvents {
    pub fn dispatch(self) {
        for msg in self.messages {
            match msg {
                PendingMessage::Log { level, text } => self.callbacks.log_msg(level, &text),
                PendingMessage::Osd {
                    level,
                    duration_ms,
                    priority,
                    text,
                } => self.callbacks.osd_msg(level, duration_ms, priority, &text),
            }
        }
        if let Some(items) = self.descriptors {
            if let Some(environment) = self.callbacks.environment {
                let mut descriptors = Vec::with_capacity(items.len() + 1);
                for (port, id, label) in items {
                    descriptors.push(retro_input_descriptor {
                        port,
                        device: RETRO_DEVICE_JOYPAD,
                        index: 0,
                        id,
                        description: label.as_ptr(),
                    });
                }
                descriptors.push(retro_input_descriptor {
                    port: 0,
                    device: 0,
                    index: 0,
                    id: 0,
                    description: std::ptr::null(),
                });
                unsafe {
                    environment(
                        RETRO_ENVIRONMENT_SET_INPUT_DESCRIPTORS,
                        descriptors.as_mut_ptr().cast::<c_void>(),
                    );
                }
            }
        }
    }
}

#[derive(Clone, Copy, Default)]
pub struct Callbacks {
    pub environment: retro_environment_t,
    pub video: retro_video_refresh_t,
    pub audio: retro_audio_sample_t,
    pub audio_batch: retro_audio_sample_batch_t,
    pub input_poll: retro_input_poll_t,
    pub input_state: retro_input_state_t,
    pub log: retro_log_printf_t,
    pub message_interface_version: u32,
}

impl Callbacks {
    pub fn log_msg(&self, level: u32, msg: &str) {
        let Some(log) = self.log else {
            return;
        };
        let sanitized = sanitize_c_string(msg);
        unsafe {
            log(level, c"[YukiNES] %s\n".as_ptr(), sanitized.as_ptr());
        }
    }

    pub fn osd_msg(&self, level: u32, duration_ms: u32, priority: u32, msg: &str) {
        let Some(environment) = self.environment else {
            return;
        };
        let sanitized = sanitize_c_string(msg);
        let mut shown = false;
        if self.message_interface_version >= 1 {
            let mut ext = retro_message_ext {
                msg: sanitized.as_ptr(),
                duration: duration_ms,
                priority,
                level,
                target: RETRO_MESSAGE_TARGET_OSD,
                msg_type: RETRO_MESSAGE_TYPE_NOTIFICATION,
                progress: -1,
            };
            shown = unsafe {
                environment(
                    RETRO_ENVIRONMENT_SET_MESSAGE_EXT,
                    (&mut ext as *mut retro_message_ext).cast::<c_void>(),
                )
            };
        }
        if !shown {
            let frames = ((u64::from(duration_ms.max(100)) * 60) / 1000).max(1) as u32;
            let mut legacy = retro_message {
                msg: sanitized.as_ptr(),
                frames,
            };
            unsafe {
                environment(
                    RETRO_ENVIRONMENT_SET_MESSAGE,
                    (&mut legacy as *mut retro_message).cast::<c_void>(),
                );
            }
        }
    }
}

fn sanitize_c_string(msg: &str) -> CString {
    if !msg.as_bytes().contains(&0) {
        if let Ok(cstr) = CString::new(msg) {
            return cstr;
        }
    }
    let clean: String = msg.chars().map(|c| if c == '\0' { ' ' } else { c }).collect();
    CString::new(clean).unwrap_or_default()
}

pub struct LibretroCore {
    pub session: HostSession,
    pub callbacks: Callbacks,
    pub options: CoreOptions,
    pub ports: [u32; 4],
    pub cheats: BTreeMap<u32, Vec<Cheat>>,
    pub loaded: bool,
    pub serialize_size: usize,
    pub serialize_scratch: Vec<u8>,
    pub video_scratch: Vec<u32>,
    pub sram_shadow: Vec<u8>,
    pub banked_ram: Vec<u8>,
    // Last live NSV1 prefix, excluding the reserved growth area in sram_shadow.
    pub sram_snapshot: Vec<u8>,
    pub selected_disk: Option<u32>,
    pub initial_disk: Option<(u32, Option<String>)>,
    pub disk_ejected: bool,
    pub floppies: Vec<crate::disk::FloppySlot>,
    pub frame_counter: u32,
    pub filter_state: [f32; 2],
    pub filter_coefficient: f32,
    pub fds_shortcuts: u8,
    pub nsf_shortcuts: u8,
    pub warned_custom_palette: bool,
    pub pending_messages: Vec<PendingMessage>,
    pub pending_descriptors: Option<Vec<(u32, u32, &'static CStr)>>,
    pub reported_geometry: retro_game_geometry,
    pub applied_expansion: Option<ExpansionDevice>,
}

impl Default for LibretroCore {
    fn default() -> Self {
        let mut session = HostSession::new();
        let mut live = session.live_config().clone();
        live.sample_rate = DEFAULT_SAMPLE_RATE;
        let _ = session.set_live_config(live);
        Self {
            session,
            callbacks: Callbacks::default(),
            options: CoreOptions::default(),
            ports: [0; 4],
            cheats: BTreeMap::new(),
            loaded: false,
            serialize_size: 0,
            serialize_scratch: Vec::new(),
            video_scratch: Vec::new(),
            sram_shadow: Vec::new(),
            banked_ram: Vec::new(),
            sram_snapshot: Vec::new(),
            selected_disk: Some(0),
            initial_disk: None,
            disk_ejected: false,
            floppies: Vec::new(),
            frame_counter: 0,
            filter_state: [0.0; 2],
            filter_coefficient: 0.0,
            fds_shortcuts: 0,
            nsf_shortcuts: 0,
            warned_custom_palette: false,
            pending_messages: Vec::new(),
            pending_descriptors: None,
            reported_geometry: retro_game_geometry::default(),
            applied_expansion: None,
        }
    }
}

impl LibretroCore {
    pub fn queue_log(&mut self, level: u32, msg: impl Into<String>) {
        self.pending_messages.push(PendingMessage::Log {
            level,
            text: msg.into(),
        });
    }

    pub fn queue_error(&mut self, msg: impl Into<String>) {
        let text = msg.into();
        self.pending_messages.push(PendingMessage::Log {
            level: RETRO_LOG_ERROR,
            text: text.clone(),
        });
        self.pending_messages.push(PendingMessage::Osd {
            level: RETRO_LOG_ERROR,
            duration_ms: 5000,
            priority: 3,
            text,
        });
    }

    pub fn queue_info(&mut self, msg: impl Into<String>) {
        let text = msg.into();
        self.pending_messages.push(PendingMessage::Log {
            level: RETRO_LOG_INFO,
            text: text.clone(),
        });
        self.pending_messages.push(PendingMessage::Osd {
            level: RETRO_LOG_INFO,
            duration_ms: 2500,
            priority: 1,
            text,
        });
    }

    pub fn queue_input_descriptors(&mut self) {
        let mut items = Vec::with_capacity(56);
        if self.session.media_kind() == MediaKind::Nsf {
            for (id, label) in [
                (RETRO_DEVICE_ID_JOYPAD_LEFT, c"Previous Track"),
                (RETRO_DEVICE_ID_JOYPAD_RIGHT, c"Next Track"),
                (RETRO_DEVICE_ID_JOYPAD_L, c"Previous Track"),
                (RETRO_DEVICE_ID_JOYPAD_R, c"Next Track"),
                (RETRO_DEVICE_ID_JOYPAD_START, c"Restart Track"),
            ] {
                items.push((0, id, label));
            }
        } else {
            let nes_names: &[(&'static CStr, u32)] = &[
                (c"B", RETRO_DEVICE_ID_JOYPAD_B),
                (c"Y (Turbo B)", RETRO_DEVICE_ID_JOYPAD_Y),
                (c"Select", RETRO_DEVICE_ID_JOYPAD_SELECT),
                (c"Start", RETRO_DEVICE_ID_JOYPAD_START),
                (c"Up", RETRO_DEVICE_ID_JOYPAD_UP),
                (c"Down", RETRO_DEVICE_ID_JOYPAD_DOWN),
                (c"Left", RETRO_DEVICE_ID_JOYPAD_LEFT),
                (c"Right", RETRO_DEVICE_ID_JOYPAD_RIGHT),
                (c"A", RETRO_DEVICE_ID_JOYPAD_A),
                (c"X (Turbo A)", RETRO_DEVICE_ID_JOYPAD_X),
            ];
            let snes_names: &[(&'static CStr, u32)] = &[
                (c"B", RETRO_DEVICE_ID_JOYPAD_B),
                (c"Y", RETRO_DEVICE_ID_JOYPAD_Y),
                (c"Select", RETRO_DEVICE_ID_JOYPAD_SELECT),
                (c"Start", RETRO_DEVICE_ID_JOYPAD_START),
                (c"Up", RETRO_DEVICE_ID_JOYPAD_UP),
                (c"Down", RETRO_DEVICE_ID_JOYPAD_DOWN),
                (c"Left", RETRO_DEVICE_ID_JOYPAD_LEFT),
                (c"Right", RETRO_DEVICE_ID_JOYPAD_RIGHT),
                (c"A", RETRO_DEVICE_ID_JOYPAD_A),
                (c"X", RETRO_DEVICE_ID_JOYPAD_X),
                (c"L", RETRO_DEVICE_ID_JOYPAD_L),
                (c"R", RETRO_DEVICE_ID_JOYPAD_R),
            ];
            for port in 0..4u32 {
                let is_snes = crate::input::is_snes_port(self, port as usize);
                let table = if is_snes { snes_names } else { nes_names };
                for &(name, id) in table {
                    items.push((port, id, name));
                }
                if port == 0 {
                    items.push((0, RETRO_DEVICE_ID_JOYPAD_L3, c"Famicom Microphone"));
                    if !is_snes {
                        items.push((0, RETRO_DEVICE_ID_JOYPAD_R3, c"Select / Coin"));
                        if self.session.fds_status().is_some() {
                            items.push((0, RETRO_DEVICE_ID_JOYPAD_L, c"FDS Next Disk Side"));
                            items.push((0, RETRO_DEVICE_ID_JOYPAD_R, c"FDS Previous Disk Side"));
                            items.push((0, RETRO_DEVICE_ID_JOYPAD_L2, c"FDS Eject / Insert Disk"));
                        } else if self.session.is_vs_system() {
                            items.push((0, RETRO_DEVICE_ID_JOYPAD_L, c"Insert Coin 1"));
                            items.push((0, RETRO_DEVICE_ID_JOYPAD_R, c"Insert Coin 2"));
                            items.push((0, RETRO_DEVICE_ID_JOYPAD_R2, c"VS Service Button"));
                        } else if self.session.playchoice_seconds().is_some() {
                            items.push((0, RETRO_DEVICE_ID_JOYPAD_L, c"Insert Coin"));
                        }
                    }
                }
            }
        }
        self.pending_descriptors = Some(items);
    }

    pub fn take_pending_events(&mut self) -> Option<PendingFrontendEvents> {
        if self.pending_messages.is_empty() && self.pending_descriptors.is_none() {
            return None;
        }
        Some(PendingFrontendEvents {
            callbacks: self.callbacks,
            messages: std::mem::take(&mut self.pending_messages),
            descriptors: self.pending_descriptors.take(),
        })
    }

    pub fn apply_options(&mut self) {
        self.apply_options_with_video(true);
    }

    pub fn apply_options_with_video(&mut self, render_video: bool) {
        let mut boot = self.session.boot_config().clone();
        boot.region_mode = match self.options.region.as_str() {
            "ntsc" => 1,
            "pal" => 2,
            "dendy" => 3,
            _ => 0,
        };
        boot.initial_ram_mode = match self.options.initial_ram.as_str() {
            "ff" => 1,
            "random" => 2,
            _ => 0,
        };
        boot.power_up_alignment = match self.options.power_up_alignment.as_str() {
            "random" => 1,
            _ => 0,
        };
        boot.enable_game_genie = self.options.game_genie;
        boot.port1_device = port_device(self.ports[0]);
        boot.port2_device = port_device(self.ports[1]);
        let desired_expansion = expansion_device(&self.options.expansion_device);
        let expansion_changed = self.applied_expansion != Some(desired_expansion);
        boot.expansion_device = desired_expansion;
        self.session.set_boot_config(boot);
        if let Some(drive) = self.session.floppy() {
            let protect = crate::disk::write_protected(self);
            if !drive.image().is_empty() && drive.write_protected() != protect {
                let _ = self.session.set_floppy_write_protected(protect);
            }
        }

        let mut live = self.session.live_config().clone();
        live.sample_rate = DEFAULT_SAMPLE_RATE;
        live.overclock_before_nmi = self.options.overclock_before_nmi;
        live.overclock_extra_lines = self.options.overclock;
        live.fds_write_protected = self.options.fds_write_protect;
        live.fds_auto_insert_disk = self.options.fds_auto_insert;
        live.composite_mode = match self.options.composite_video.as_str() {
            "auto" => yukines_bridge::CompositeVideoMode::Auto,
            "ntsc_composite" => yukines_bridge::CompositeVideoMode::NtscComposite,
            "ntsc_svideo" => yukines_bridge::CompositeVideoMode::NtscSVideo,
            "pal_composite" => yukines_bridge::CompositeVideoMode::PalComposite,
            _ => yukines_bridge::CompositeVideoMode::Off,
        };
        live.composite_merge_fields = self.options.composite_merge_fields;
        live.color_settings = self.options.color_settings;
        live.unlimited_sprites = self.options.unlimited_sprites;
        live.adaptive_sprite_limit = self.options.adaptive_sprite_limit;
        live.stereo = self.options.stereo;
        live.reduce_dmc_popping = self.options.reduce_dmc_popping;
        live.silence_triangle_high_freq = self.options.silence_triangle_high_freq;
        live.clean_n163 = self.options.clean_n163;
        live.nsf_playback = self.options.nsf_playback;
        let profile = yukines_bridge::audio_profile::PROFILES[self.options.profile];
        live.expansion_percent = profile.expansion_percent;
        let coefficient = yukines_bridge::audio_profile::low_pass(
            profile.cutoff as f32, DEFAULT_SAMPLE_RATE as f32,
        );
        if coefficient != self.filter_coefficient {
            self.filter_state = [0.0; 2];
            self.filter_coefficient = coefficient;
        }
        live.stereo_delay_ms = self.options.stereo_delay_ms;
        live.enable_expansion = self.options.expansion_audio;
        live.epsm_volume = self.options.epsm_volume;
        live.swap_duty_cycles = self.options.swap_duty_cycles;
        live.reverse_dmc_bits = self.options.reverse_dmc_bits;
        live.controller_mode = match self.options.controller_mode.as_str() {
            "nes" => ControllerMode::Nes,
            "famicom" => ControllerMode::Famicom,
            "fourscore" => ControllerMode::FourScore,
            "famicom_4p" => ControllerMode::FamicomFourPlayer,
            _ => {
                if self.ports[2] != RETRO_DEVICE_NONE || self.ports[3] != RETRO_DEVICE_NONE {
                    ControllerMode::FourScore
                } else {
                    ControllerMode::Nes
                }
            }
        };
        live.vt03_palette_style = match self.options.vt03_palette_style.as_str() {
            "hardware" => Vt03PaletteStyle::Hardware,
            "emuvt" => Vt03PaletteStyle::EmuVt,
            _ => Vt03PaletteStyle::Ntsc,
        };
        live.vt32_remove_blueish_cast = self.options.vt32_remove_blueish_cast;
        live.vt369_sound_mode = match self.options.vt369_sound_mode.as_str() {
            "hle" => Vt369SoundMode::Hle,
            _ => Vt369SoundMode::Lle,
        };
        let _ = self.session.set_live_config_with_video(live, render_video);

        if self.loaded && expansion_changed {
            self.session.reconnect_devices_with_video(render_video);
        }
        self.applied_expansion = Some(desired_expansion);

        let mut palette = crate::options_data::PALETTE_VALUES
            .iter()
            .position(|option| option.value.to_bytes() == self.options.palette.as_bytes())
            .and_then(tools::palette_at)
            .unwrap_or_default();
        if self.options.palette == "custom" {
            let system_dir = self.session.boot_config().bios.system_dir.clone();
            let path = std::path::Path::new(&system_dir).join("yukines.pal");
            match std::fs::read(&path).and_then(|data| {
                Palette::from_pal_file(&data).map_err(|e| std::io::Error::other(e.to_string()))
            }) {
                Ok(custom) => {
                    palette = custom;
                    self.warned_custom_palette = false;
                }
                Err(err) => {
                    if !self.warned_custom_palette && !system_dir.is_empty() {
                        self.warned_custom_palette = true;
                        self.queue_log(
                            RETRO_LOG_WARN,
                            format!("Failed to load custom palette {}: {err}", path.display()),
                        );
                    }
                }
            }
        } else {
            self.warned_custom_palette = false;
        }
        self.session.set_palette_with_render(palette, render_video);
    }

    // Queue display updates while CORE is held. The outer with_core unlock
    // sends them to the frontend and handles any deferred variable reads.
    pub fn publish_display_context(&self, reset_cache: bool) {
        let composite_active = matches!(
            self.options.composite_video.as_str(),
            "auto" | "ntsc_composite" | "ntsc_svideo" | "pal_composite"
        );
        let composite_merge = matches!(
            self.options.composite_video.as_str(),
            "auto" | "ntsc_composite" | "pal_composite"
        );
        let cart = self.session.cart_info();
        let n163 = cart.as_ref().is_some_and(|c| matches!(c.mapper_number, 19 | 532))
            || self.session.nsf_info().is_some_and(|nsf| nsf.expansion_flags & 0x10 != 0);
        crate::options::update_display_context(
            self.callbacks.environment,
            self.session.media_kind(),
            cart.map(|info| info.console_kind),
            self.session.floppy().is_some(),
            crate::options::AudioDisplay {
                stereo: self.options.stereo,
                expansion: self.options.expansion_audio,
                n163,
            },
            crate::options::CompositeDisplay {
                supported: !self.loaded || self.session.supports_composite(),
                active: composite_active,
                merge: composite_merge,
            },
            reset_cache,
        );
    }

    /// Returns `(left, right, top, bottom)` overscan pixels scaled to the given frame size.
    pub fn overscan_edges(&self, width: u32, height: u32) -> (u32, u32, u32, u32) {
        (
            self.options.overscan_left as u32 * width / 256,
            self.options.overscan_right as u32 * width / 256,
            self.options.overscan_top as u32 * height / 240,
            self.options.overscan_bottom as u32 * height / 240,
        )
    }

    pub fn geometry(&self) -> retro_game_geometry {
        let (full_w, full_h) = self.session.framebuffer_size();
        let (full_w, full_h) = (full_w as u32, full_h as u32);
        let (left, right, top, bottom) = self.overscan_edges(full_w, full_h);
        let width = full_w.saturating_sub(left + right).max(1);
        let height = full_h.saturating_sub(top + bottom).max(1);
        // Preserve logical 256x240 aspect ratio under non-uniform horizontal oversampling (e.g. 512x240 composite).
        let logical_w = (width as f32) * (256.0 / full_w.max(1) as f32);
        let logical_h = (height as f32) * (240.0 / full_h.max(1) as f32);
        let screens = if self.session.is_vs_dual() { 2.0 } else { 1.0 };
        let aspect_ratio = screens * match self.options.aspect_ratio.as_str() {
            "8:7" => (logical_w * 8.0) / (logical_h * 7.0),
            "1:1" | "auto" => logical_w / logical_h,
            _ => 4.0 / 3.0,
        };
        retro_game_geometry {
            base_width: width,
            base_height: height,
            max_width: 512,
            max_height: 480,
            aspect_ratio,
        }
    }

    pub fn initialize_after_load(&mut self) {
        self.banked_ram = if self.session.banked_work_ram().is_some() {
            vec![0; 8192]
        } else {
            Vec::new()
        };
        self.refresh_banked_ram();
        self.reported_geometry = self.geometry();
        self.applied_expansion = Some(self.session.boot_config().expansion_device);
        self.serialize_scratch = Vec::new();
        // The frontend keeps the pointers and sizes obtained at load time.
        // Reserve the largest sparse Flash image, but compare only live bytes.
        let (growth, battery_growth) = self.session.cart_info().map_or((0, 0), |cart| {
            let pages = |size: usize| size.div_ceil(4096) * (4096 + 4);
            let state = match cart.mapper_number {
                30 if cart.battery => pages(cart.prg_len.max(16384)),
                111 if cart.chr_is_ram || cart.battery => pages(512 * 1024),
                342 => yukines_core::mappers::m256_399::mapper342::MAX_FLASH_PAYLOAD,
                6 | 8 | 17 | 406 | 451 | 595 => pages(cart.prg_len),
                12 if cart.submapper == 1 => pages(cart.prg_len),
                169 | 602 | 761 => yukines_core::mappers::common::floppy::MAX_IMAGE
                    .saturating_sub(self.session.floppy().map_or(0, |d| d.image().len())),
                446 | 561 | 562 | 682 => {
                    pages(cart.prg_len) + if cart.chr_is_ram { 0 } else { pages(cart.chr_len) }
                }
                _ => 0,
            };
            (state, if matches!(cart.mapper_number, 342 | 682) { state } else { 0 })
        });
        self.serialize_size = if self.session.media_kind() == MediaKind::Nsf {
            0
        } else {
            self.session
                .save_state_into(&mut self.serialize_scratch)
                .ok()
                .map(|()| {
                    (self.serialize_scratch.len() + SERIALIZE_HEADROOM_BYTES + growth + crate::state::TRAILER_LEN + 15) & !15
                })
                .unwrap_or(0)
        };
        self.sram_shadow = if self.session.has_save_ram() && !self.session.has_direct_save_ram() {
            self.session.export_battery_bytes().unwrap_or_default()
        } else {
            Vec::new()
        };
        self.sram_snapshot = self.sram_shadow.clone();
        if !self.sram_snapshot.is_empty() {
            self.sram_shadow.resize(self.sram_snapshot.len() + battery_growth, 0);
        }
        if let Some(drive) = self.session.floppy() {
            self.initial_disk = None;
            self.selected_disk = (!drive.image().is_empty()).then_some(0);
            self.disk_ejected = !drive.inserted();
        } else if let Some(status) = self.session.fds_status() {
            let mut target_side = status.current_side.max(0) as u32;
            if let Some((initial, initial_path)) = self.initial_disk.take() {
                let path_matches = initial_path
                    .as_deref()
                    .is_some_and(|p| self.session.rom_path() == Some(p));
                // Per libretro.h, an invalid or mismatched initial index falls back to 0.
                if path_matches && (initial as usize) < status.side_count {
                    target_side = initial;
                } else {
                    target_side = 0;
                }
                let _ = self.session.fds_insert_disk(target_side as i32);
            }
            self.selected_disk = Some(target_side);
            self.disk_ejected = false;
        } else {
            self.initial_disk = None;
            self.selected_disk = None;
            self.disk_ejected = false;
        }
        self.cheats.clear();
        self.session.set_cheats(Vec::new());
        self.frame_counter = 0;
        self.filter_state = [0.0; 2];
        self.fds_shortcuts = 0;
        self.nsf_shortcuts = 0;
    }

    /// Always drain the APU, including frames the frontend elects to mute.
    /// Keeps audio-profile filter state deterministic unless `hard_disable_audio`
    /// is set by the frontend.
    pub fn output_audio(&mut self, audio_enabled: bool, hard_disable_audio: bool) {
        let Ok(samples) = self.session.read_audio_stereo_frames_mut() else { return };
        if !hard_disable_audio && self.filter_coefficient != 0.0 {
            for frame in samples.chunks_exact_mut(2) {
                for (sample, state) in frame.iter_mut().zip(&mut self.filter_state) {
                    *state += self.filter_coefficient * (f32::from(*sample) - *state);
                    *sample = state.round() as i16;
                }
            }
        }
        if !audio_enabled || hard_disable_audio {
            return;
        }
        if let Some(batch) = self.callbacks.audio_batch {
            unsafe { batch(samples.as_ptr(), samples.len() / 2) };
        } else if let Some(audio) = self.callbacks.audio {
            for pair in samples.chunks_exact(2) {
                unsafe { audio(pair[0], pair[1]) };
            }
        }
    }

    pub fn sync_sram_from_frontend(&mut self) {
        let live = &self.sram_shadow[..self.sram_snapshot.len()];
        if live != self.sram_snapshot {
            // The frontend can load a larger image into the reserved tail.
            let _ = self.session.import_battery_bytes(&self.sram_shadow);
            self.sram_snapshot.copy_from_slice(live);
        }
    }

    pub fn update_sram_shadow(&mut self) {
        if self.sram_shadow.is_empty() {
            return;
        }
        // The save-state encoder and the battery exporter both replace
        // their output and never need scratch space at the same time.
        let bytes = &mut self.serialize_scratch;
        if self.session.export_battery_bytes_into(bytes).is_err()
            || bytes.len() > self.sram_shadow.len()
        {
            return;
        }

        let previous = self.sram_snapshot.len();
        if bytes.len() < previous {
            self.sram_shadow[bytes.len()..previous].fill(0);
        }
        let live = &mut self.sram_shadow[..bytes.len()];
        if live != bytes.as_slice() {
            live.copy_from_slice(bytes);
        }
        // Only swap private buffers. The address advertised to the
        // frontend must stay valid through state loads and flash erases.
        std::mem::swap(&mut self.sram_snapshot, bytes);
    }

    pub fn memory_size(&self, id: u32) -> usize {
        match id {
            RETRO_MEMORY_SYSTEM_RAM if self.loaded => self.session.system_ram_slice().len(),
            RETRO_MEMORY_SAVE_RAM if self.loaded => self
                .session
                .direct_save_ram()
                .map(|ram| ram.len())
                .unwrap_or(self.sram_shadow.len()),
            _ => 0,
        }
    }

    pub fn sync_cheats(&mut self) {
        let flattened = self
            .cheats
            .values()
            .flat_map(|entries| entries.iter().cloned())
            .collect();
        self.session.set_cheats(flattened);
    }

    pub fn region(&self) -> u32 {
        match self.session.machine().unwrap_or(Machine::Ntsc) {
            Machine::Ntsc => 0,
            Machine::Pal | Machine::Dendy => 1,
        }
    }
}

fn port_device(device: u32) -> PortDevice {
    match device {
        RETRO_DEVICE_LIGHTGUN => PortDevice::Zapper,
        RETRO_DEVICE_POINTER => PortDevice::Arkanoid,
        RETRO_DEVICE_SNES_JOYPAD => PortDevice::SnesController,
        RETRO_DEVICE_JOYPAD => PortDevice::NesController,
        _ => PortDevice::StandardPad,
    }
}

pub fn format_nsf_osd(info: &yukines_bridge::NsfInfo) -> String {
    let track_label = info
        .metadata
        .tracks
        .get(info.current_song.saturating_sub(1) as usize)
        .map(|t| t.label.trim())
        .filter(|s| !s.is_empty());
    let title = track_label.unwrap_or_else(|| info.title.trim());
    if title.is_empty() {
        format!("NSF [{}/{}]", info.current_song, info.total_songs)
    } else {
        format!("[{}/{}] {}", info.current_song, info.total_songs, title)
    }
}

pub fn format_fds_side(side: usize) -> String {
    let disk = side / 2 + 1;
    let letter = if side % 2 == 0 { 'A' } else { 'B' };
    format!("FDS: Disk {disk} Side {letter}")
}

fn expansion_device(name: &str) -> ExpansionDevice {
    match name {
        "none" => ExpansionDevice::None,
        "konami_hyper_shot" => ExpansionDevice::KonamiHyperShot,
        "city_patrolman" => ExpansionDevice::CityPatrolmanLightgun,
        "um6578_keyboard" => ExpansionDevice::Um6578Keyboard,
        "um6578_mouse" => ExpansionDevice::Um6578Mouse,
        "yuxing_keyboard" => ExpansionDevice::YuxingKeyboard,
        _ => ExpansionDevice::Auto,
    }
}
