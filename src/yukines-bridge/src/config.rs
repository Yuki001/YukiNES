use std::path::Path;

use crate::{CompositeVideoMode, VideoColorSettings, Vt03PaletteStyle, Vt369SoundMode};
use yukines_core::input::{ControllerMode, ExpansionDevice};
use yukines_core::EmulatorConfig;

/// Controller hardware connected to one NES port.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PortDevice {
    #[default]
    StandardPad,
    Zapper,
    Arkanoid,
    SuborMouse,
    SuborMouse24,
    SnesMouse,
    SnesController,
    NesController,
    VirtualBoyController,
    YuxingMouse,
}

impl PortDevice {
    pub fn as_core_name(self) -> &'static str {
        match self {
            PortDevice::StandardPad => "StandardPad",
            PortDevice::Zapper => "Zapper",
            PortDevice::Arkanoid => "Arkanoid",
            PortDevice::SuborMouse => "SuborMouse",
            PortDevice::SuborMouse24 => "SuborMouse24",
            PortDevice::SnesMouse => "SnesMouse",
            PortDevice::SnesController => "SnesController",
            PortDevice::VirtualBoyController => "VirtualBoyController",
            PortDevice::NesController => "NesController",
            PortDevice::YuxingMouse => "YuxingMouse",
        }
    }
}

/// Battery persistence ownership.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BatteryMode {
    #[default]
    DiskBesideRom,
    HostManaged,
}

/// Explicit firmware paths or a libretro-style system directory.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BiosConfig {
    pub fds_bios_path: String,
    pub study_box_bios_path: String,
    pub game_genie_bios_path: String,
    pub epsm_adpcm_rom_path: String,
    pub system_dir: String,
}

impl BiosConfig {
    pub fn resolved_fds_path(&self) -> String {
        resolve_bios(&self.fds_bios_path, &self.system_dir, "disksys.rom")
    }

    pub fn resolved_study_box_path(&self) -> String {
        resolve_bios(&self.study_box_bios_path, &self.system_dir, "studybox.nes")
    }

    pub fn resolved_game_genie_path(&self) -> String {
        resolve_bios(
            &self.game_genie_bios_path,
            &self.system_dir,
            "gamegenie.nes",
        )
    }

    pub fn resolved_epsm_adpcm_path(&self) -> String {
        resolve_epsm_adpcm_path(&self.epsm_adpcm_rom_path, Path::new(&self.system_dir))
    }
}

/// Uses the explicit rhythm ROM path or the first candidate in the firmware directory.
/// An empty result lets the emulator search beside the game ROM.
pub fn resolve_epsm_adpcm_path(explicit: &str, dir: &Path) -> String {
    if !explicit.trim().is_empty() {
        return explicit.to_owned();
    }
    if dir.to_str().is_some_and(|path| path.trim().is_empty()) {
        return String::new();
    }
    yukines_core::audio::ymf288::ADPCM_ROM_NAMES
        .iter()
        .map(|name| dir.join(name))
        .find(|path| path.is_file())
        .map_or_else(String::new, |path| path.to_string_lossy().into_owned())
}

fn resolve_bios(explicit: &str, system_dir: &str, file_name: &str) -> String {
    if !explicit.trim().is_empty() {
        return explicit.to_string();
    }
    if system_dir.trim().is_empty() {
        return String::new();
    }
    Path::new(system_dir)
        .join(file_name)
        .to_string_lossy()
        .into_owned()
}

/// Settings applied when media is loaded or the machine is power-cycled.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BootConfig {
    pub region_mode: u8,
    pub initial_ram_mode: u8,
    pub power_up_alignment: u8,
    pub auto_patch: bool,
    pub enable_game_genie: bool,
    pub bios: BiosConfig,
    pub port1_device: PortDevice,
    pub port2_device: PortDevice,
    pub expansion_device: ExpansionDevice,
    pub rewind_interval: i32,
    pub rewind_capacity: usize,
    pub dip_switch: Option<u8>,
}

impl Default for BootConfig {
    fn default() -> Self {
        let core = EmulatorConfig::default();
        Self {
            region_mode: core.region_mode,
            initial_ram_mode: core.initial_ram_mode,
            power_up_alignment: core.power_up_alignment,
            auto_patch: core.auto_patch,
            enable_game_genie: core.enable_game_genie,
            bios: BiosConfig::default(),
            port1_device: PortDevice::StandardPad,
            port2_device: PortDevice::StandardPad,
            expansion_device: core.expansion_device,
            rewind_interval: core.rewind_interval,
            rewind_capacity: core.rewind_capacity,
            dip_switch: core.dip_switch,
        }
    }
}

/// Settings that can be changed while a game is running.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveConfig {
    pub sample_rate: i32,
    pub stereo: bool,
    pub stereo_delay_ms: i32,
    pub swap_duty_cycles: bool,
    pub reverse_dmc_bits: bool,
    pub reduce_dmc_popping: bool,
    pub silence_triangle_high_freq: bool,
    pub clean_n163: bool,
    pub expansion_percent: u16,
    pub enable_pulse1: bool,
    pub enable_pulse2: bool,
    pub enable_triangle: bool,
    pub enable_noise: bool,
    pub enable_dmc: bool,
    pub enable_expansion: bool,
    pub epsm_volume: i32,
    pub nsf_playback: crate::NsfPlayback,
    pub channel_volumes: [i32; 12],
    pub channel_enabled: [bool; 12],
    pub channel_pans: [i32; 12],
    pub controller_mode: ControllerMode,
    pub hide_background: bool,
    pub hide_sprites: bool,
    pub unlimited_sprites: bool,
    /// When sprite expansion is enabled, preserve lines that look like masks.
    pub adaptive_sprite_limit: bool,
    pub overclock_before_nmi: i32,
    pub overclock_extra_lines: i32,
    pub fds_write_protected: bool,
    pub fds_auto_insert_disk: bool,
    pub fds_fast_forward_on_load: bool,
    pub composite_mode: CompositeVideoMode,
    pub composite_merge_fields: bool,
    pub color_settings: VideoColorSettings,
    pub run_ahead_frames: u8,
    pub vt03_palette_style: Vt03PaletteStyle,
    pub vt32_remove_blueish_cast: bool,
    pub vt369_sound_mode: Vt369SoundMode,
    /// Explicit external firmware path. An empty path leaves embedded firmware or host bytes.
    pub vt369_bios_path: String,
}

impl Default for LiveConfig {
    fn default() -> Self {
        let core = EmulatorConfig::default();
        Self {
            sample_rate: 44_100,
            stereo: false,
            stereo_delay_ms: 0,
            swap_duty_cycles: false,
            reverse_dmc_bits: false,
            reduce_dmc_popping: false,
            silence_triangle_high_freq: true,
            clean_n163: true,
            expansion_percent: 100,
            enable_pulse1: true,
            enable_pulse2: true,
            enable_triangle: true,
            enable_noise: true,
            enable_dmc: true,
            enable_expansion: true,
            epsm_volume: 100,
            nsf_playback: crate::NsfPlayback::default(),
            channel_volumes: [100; 12],
            channel_enabled: [true; 12],
            channel_pans: [-50, 50, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
            controller_mode: ControllerMode::Nes,
            hide_background: false,
            hide_sprites: false,
            unlimited_sprites: false,
            adaptive_sprite_limit: false,
            overclock_before_nmi: 0,
            overclock_extra_lines: 0,
            fds_write_protected: false,
            fds_auto_insert_disk: false,
            fds_fast_forward_on_load: false,
            composite_mode: CompositeVideoMode::Off,
            composite_merge_fields: false,
            color_settings: VideoColorSettings::default(),
            run_ahead_frames: 0,
            vt03_palette_style: core.vt03_palette_style,
            vt32_remove_blueish_cast: core.vt32_remove_blueish_cast,
            vt369_sound_mode: core.vt369_sound_mode,
            vt369_bios_path: String::new(),
        }
    }
}
