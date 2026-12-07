use std::collections::BTreeMap;

use yukines_bridge::config::PortDevice;
use yukines_bridge::{tools, HostSession};
use yukines_core::input::ControllerMode;
use yukines_core::ppu::Palette;
use yukines_core::rom::Cheat;
use yukines_core::Machine;

use crate::options::CoreOptions;
use crate::sys::*;

#[derive(Clone, Copy, Default)]
pub struct Callbacks {
    pub environment: retro_environment_t,
    pub video: retro_video_refresh_t,
    pub audio: retro_audio_sample_t,
    pub audio_batch: retro_audio_sample_batch_t,
    pub input_poll: retro_input_poll_t,
    pub input_state: retro_input_state_t,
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
    pub sram_shadow: Vec<u8>,
    pub sram_hash: u64,
    pub selected_disk: Option<u32>,
    pub initial_disk: Option<(u32, Option<String>)>,
    pub disk_ejected: bool,
    pub frame_counter: u32,
    pub fds_shortcuts: u8,
    pub reported_geometry: retro_game_geometry,
}

impl Default for LibretroCore {
    fn default() -> Self {
        Self {
            session: HostSession::new(),
            callbacks: Callbacks::default(),
            options: CoreOptions::default(),
            ports: [0; 4],
            cheats: BTreeMap::new(),
            loaded: false,
            serialize_size: 0,
            serialize_scratch: Vec::new(),
            sram_shadow: Vec::new(),
            sram_hash: 0,
            selected_disk: Some(0),
            initial_disk: None,
            disk_ejected: false,
            frame_counter: 0,
            fds_shortcuts: 0,
            reported_geometry: retro_game_geometry::default(),
        }
    }
}

impl LibretroCore {
    pub fn apply_options(&mut self) {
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
        boot.port1_device = port_device(self.ports[0]);
        boot.port2_device = port_device(self.ports[1]);
        self.session.set_boot_config(boot);

        let mut live = self.session.live_config().clone();
        live.overclock_extra_lines = self.options.overclock;
        live.fds_write_protected = self.options.fds_write_protect;
        live.unlimited_sprites = self.options.unlimited_sprites;
        live.stereo = self.options.stereo;
        live.stereo_delay_ms = self.options.stereo_delay_ms;
        live.enable_expansion = self.options.expansion_audio;
        live.swap_duty_cycles = self.options.swap_duty_cycles;
        live.reverse_dmc_bits = self.options.reverse_dmc_bits;
        live.controller_mode = if self.options.fourscore == "enabled"
            || (self.options.fourscore == "auto"
                && (self.ports[2] != RETRO_DEVICE_NONE || self.ports[3] != RETRO_DEVICE_NONE))
        {
            ControllerMode::FourScore
        } else {
            ControllerMode::Nes
        };
        let _ = self.session.set_live_config(live);

        let palette_id = match self.options.palette.as_str() {
            "sony_cxa2025" => 1,
            "fbx_nostalgia" => 2,
            "fbx_yuv" => 3,
            "monochrome" => 4,
            "green" => 5,
            _ => 0,
        };
        let mut palette = tools::palette_preset(palette_id).unwrap_or_default();
        if self.options.palette == "custom" {
            let system_dir = self.session.boot_config().bios.system_dir.clone();
            let path = std::path::Path::new(&system_dir).join("yukines.pal");
            if let Ok(data) = std::fs::read(path) {
                if let Ok(custom) = Palette::from_pal_file(&data) {
                    palette = custom;
                }
            }
        }
        self.session.set_palette(palette);
    }

    pub fn overscan(&self, width: u32, height: u32) -> (u32, u32) {
        (
            self.options.overscan_h as u32 * width / 256,
            self.options.overscan_v as u32 * height / 240,
        )
    }

    pub fn geometry(&self) -> retro_game_geometry {
        let (width, height) = self.session.framebuffer_size();
        let (width, height) = (width as u32, height as u32);
        let (horizontal, vertical) = self.overscan(width, height);
        let width = width - horizontal * 2;
        let height = height - vertical * 2;
        let aspect_ratio = match self.options.aspect_ratio.as_str() {
            "8:7" => 8.0 / 7.0,
            "auto" => width as f32 / height as f32,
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
        self.reported_geometry = self.geometry();
        self.serialize_scratch = Vec::new();
        self.serialize_size = if self.session.media_kind() == yukines_bridge::MediaKind::Nsf {
            0
        } else {
            self.session
                .save_state_into(&mut self.serialize_scratch)
                .ok()
                .map(|()| (self.serialize_scratch.len() + 4096 + 15) & !15)
                .unwrap_or(0)
        };
        self.sram_shadow = if self.session.has_save_ram() && !self.session.has_direct_save_ram() {
            self.session.export_battery_bytes().unwrap_or_default()
        } else {
            Vec::new()
        };
        self.sram_hash = hash(&self.sram_shadow);
        if let Some(status) = self.session.fds_status() {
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
        self.fds_shortcuts = 0;
    }

    pub fn sync_sram_from_frontend(&mut self) {
        if self.sram_shadow.is_empty() || hash(&self.sram_shadow) == self.sram_hash {
            return;
        }
        let bytes = self.sram_shadow.clone();
        let _ = self.session.import_battery_bytes(&bytes);
        self.sram_hash = hash(&self.sram_shadow);
    }

    pub fn update_sram_shadow(&mut self) {
        if self.sram_shadow.is_empty() {
            return;
        }
        if let Ok(bytes) = self.session.export_battery_bytes() {
            if bytes.len() == self.sram_shadow.len() {
                self.sram_shadow.copy_from_slice(&bytes);
                self.sram_hash = hash(&self.sram_shadow);
            }
        }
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
        _ => PortDevice::StandardPad,
    }
}

pub fn hash(data: &[u8]) -> u64 {
    let mut value = 0xCBF2_9CE4_8422_2325u64;
    for byte in data {
        value ^= u64::from(*byte);
        value = value.wrapping_mul(0x0000_0100_0000_01B3);
    }
    value
}
