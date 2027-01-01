//! Top-level emulator machine.

mod replay;
pub use replay::LiveOutput;

use crate::bus::Bus;
use crate::error::{EmuError, EmuResult};
use crate::input::{ExpansionDevice, TapeImage, TapeStatus};
use crate::machine::Machine;
use crate::machine_core::MachineCore;
use crate::media::nsf::NsfPlayer;
use crate::ppu::{
    CompositeDecoder, CompositeVideoMode, Palette, VideoColorSettings, COMPOSITE_HEIGHT,
    COMPOSITE_WIDTH, FB_HEIGHT, FB_WIDTH,
};
use crate::rewind::RewindBuffer;
use crate::rom::loader;
use crate::rom::{Cartridge, GameGenieBios};
use crate::savestate::{
    StateReader, StateWriter, VtState, CURRENT_STATE_VERSION, MIN_STATE_VERSION, STATE_MAGIC,
    VT_M1_MAGIC, VT_M2_MAGIC, VT_M3_MAGIC, VT_M4_MAGIC, VT_STATE_VERSION,
};

use crate::vt::{palette::Vt03PaletteStyle, vt369_spu::BIOS_SIZE, Vt369SoundMode};
use std::sync::Arc;

/// Optional trailing save-state tag for VS System board protection registers.
const VS_PROT_STATE_TAG: &[u8; 4] = b"VSPR";
/// Optional trailing save-state tag for FDS manual-eject / auto-insert state.
const FDS_AUTO_STATE_TAG: &[u8; 4] = b"FDSA";
/// Optional self-delimited tag for lag-frame tracking state.
pub(crate) const LAG_TRAILER_TAG: &[u8; 4] = b"LAGC";
pub(crate) const LAG_TRAILER_PAYLOAD_LEN: usize = 13;

#[derive(Clone, Copy, PartialEq, Eq)]
enum StateContents {
    Machine,
    WithLag,
    // Replay carries its own LAGC block after the presentation data.
    Checkpoint,
}

/// Borrowed ARGB8888 pixels and their matching dimensions and stride.
#[derive(Clone, Copy, Debug)]
pub struct FrameView<'a> {
    pub pixels: &'a [u32],
    pub width: u32,
    pub height: u32,
    pub pitch_pixels: u32,
}

/// Emulator configuration (the single source of truth for the core).
#[derive(Clone, Debug)]
pub struct EmulatorConfig {
    /// Power-on RAM fill mode: 0 = `0x00`, 1 = `0xFF`, 2 = random.
    pub initial_ram_mode: u8,
    /// Power-up CPU/PPU alignment: 0 = default, 1 = randomize, 2 = increment.
    pub power_up_alignment: u8,
    /// Machine region: 0 = Auto (from ROM header), 1 = NTSC, 2 = PAL, 3 = Dendy.
    pub region_mode: u8,
    /// Auto-apply a same-stem sidecar patch next to the ROM.
    pub auto_patch: bool,
    /// Save battery-backed memory during lifecycle transitions.
    pub auto_save_battery: bool,
    /// Load an existing `.sav` while constructing a cartridge.
    pub load_battery_from_disk: bool,
    pub enable_game_genie: bool,
    pub game_genie_bios_path: String,
    /// FDS BIOS (`disksys.rom`) path; empty means "look next to the image".
    pub fds_bios_path: String,
    /// Study Box BIOS (mapper 186) path.
    pub study_box_bios_path: String,
    /// Optional 8 KiB rhythm ROM. An empty path searches beside the game.
    pub epsm_adpcm_rom_path: String,
    /// Controller port device names, including "SuborMouse", "SuborMouse24" and "SnesMouse".
    pub port1_device: String,
    pub port2_device: String,
    pub expansion_device: ExpansionDevice,
    /// Frames between rewind snapshots.
    pub rewind_interval: i32,
    /// Maximum snapshots kept (~30s at the default interval).
    pub rewind_capacity: usize,
    pub vt03_palette_style: Vt03PaletteStyle,
    pub vt32_remove_blueish_cast: bool,
    pub vt369_sound_mode: Vt369SoundMode,
    /// Composite NTSC/PAL signal simulation mode (Off = clean RGB).
    pub composite_mode: CompositeVideoMode,
    /// When true, averages adjacent subcarrier field phases to reduce dot crawl flicker.
    pub composite_merge_fields: bool,
    /// Full picture-color and composite-video signal tuning parameters.
    pub color_settings: VideoColorSettings,
    /// Optional power-on DIP switch override for VS System and multicart boards.
    /// `None` keeps each board's power-on default.
    pub dip_switch: Option<u8>,
    /// Automatically eject/insert matching FDS disk sides when the BIOS requests a swap.
    pub fds_auto_insert_disk: bool,
}

impl Default for EmulatorConfig {
    fn default() -> Self {
        EmulatorConfig {
            initial_ram_mode: 0,
            power_up_alignment: 0,
            region_mode: 0,
            auto_patch: false,
            auto_save_battery: true,
            load_battery_from_disk: true,
            enable_game_genie: false,
            game_genie_bios_path: String::new(),
            fds_bios_path: String::new(),
            study_box_bios_path: String::new(),
            epsm_adpcm_rom_path: String::new(),
            port1_device: "StandardPad".to_string(),
            port2_device: "StandardPad".to_string(),
            expansion_device: ExpansionDevice::Auto,
            rewind_interval: 6,
            rewind_capacity: 300,
            vt03_palette_style: Vt03PaletteStyle::default(),
            vt32_remove_blueish_cast: true,
            vt369_sound_mode: Vt369SoundMode::default(),
            composite_mode: CompositeVideoMode::Off,
            composite_merge_fields: false,
            color_settings: VideoColorSettings::default(),
            dip_switch: None,
            fds_auto_insert_disk: false,
        }
    }
}

/// Deterministic SplitMix64 PRNG (no `rand` dependency).
#[derive(Clone, Debug)]
struct SplitMix64 {
    state: u64,
}

impl SplitMix64 {
    fn new(seed: u64) -> Self {
        SplitMix64 { state: seed }
    }

    fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn fill(&mut self, dst: &mut [u8]) {
        for chunk in dst.chunks_mut(8) {
            let bytes = self.next_u64().to_le_bytes();
            let n = chunk.len();
            chunk.copy_from_slice(&bytes[..n]);
        }
    }
}

/// Top-level emulator: machine core, configuration and rewind buffer.
pub struct Emulator {
    pub config: EmulatorConfig,
    /// `None` until a ROM (or other media) is loaded.
    pub machine: Option<MachineCore>,
    /// NSF/NSFE playback state, present only for music files.
    pub nsf: Option<NsfPlayer>,
    rewind: RewindBuffer,
    buttons1: u8,
    buttons2: u8,
    vs_coin_frames: i32,
    vs_coin2_frames: i32,
    vs_service_frames: i32,
    alignment_counter: u32,
    ram_rng: SplitMix64,
    vt369_bios: Option<Arc<[u8; BIOS_SIZE]>>,
    composite_decoder: Option<CompositeDecoder>,
    composite_active: bool,
    run_ahead_fb: Vec<u32>,
    run_ahead_raw: Vec<u16>,
}

impl Default for Emulator {
    fn default() -> Self {
        Self::new()
    }
}

impl Emulator {
    /// Creates an emulator with default configuration and no media loaded.
    pub fn new() -> Self {
        Emulator {
            config: EmulatorConfig::default(),
            machine: None,
            nsf: None,
            rewind: RewindBuffer::new(),
            buttons1: 0,
            buttons2: 0,
            vs_coin_frames: 0,
            vs_coin2_frames: 0,
            vs_service_frames: 0,
            alignment_counter: 0,
            vt369_bios: None,
            ram_rng: SplitMix64::new(0x2545_F491_4F6C_DD1D),
            composite_decoder: None,
            composite_active: false,
            run_ahead_fb: Vec::new(),
            run_ahead_raw: Vec::new(),
        }
    }

    fn core(&self) -> &MachineCore {
        self.machine.as_ref().expect("no media loaded")
    }

    fn core_mut(&mut self) -> &mut MachineCore {
        self.machine.as_mut().expect("no media loaded")
    }

    /// The running machine's bus.
    pub fn bus(&self) -> &Bus {
        &self.core().bus
    }

    /// Mutable access to the running machine's bus.
    pub fn bus_mut(&mut self) -> &mut Bus {
        &mut self.core_mut().bus
    }

    /// The running machine's CPU.
    pub fn cpu(&self) -> &crate::cpu::Cpu6502 {
        &self.core().cpu
    }

    /// The loaded cartridge.
    pub fn cart(&self) -> &Cartridge {
        &self.core().bus.cart
    }

    /// Mutable access to the loaded cartridge.
    pub fn cart_mut(&mut self) -> &mut Cartridge {
        &mut self.core_mut().bus.cart
    }

    /// True when a machine is loaded.
    pub fn is_loaded(&self) -> bool {
        self.machine.is_some()
    }

    /// The other CPU and screen on a VS. DualSystem or protection board.
    pub fn vs_peer(&self) -> Option<&MachineCore> {
        self.machine.as_ref()?.vs_peer.as_deref()
    }

    /// The 256×240 ARGB8888 compatibility framebuffer.
    pub fn framebuffer(&self) -> &[u32] {
        &self.bus().ppu.framebuffer[..]
    }

    /// Dimensions of the native frame returned by [Self::frame_view].
    pub fn framebuffer_size(&self) -> (usize, usize) {
        if self.composite_active && self.composite_decoder.is_some() {
            return (COMPOSITE_WIDTH, COMPOSITE_HEIGHT);
        }
        self.machine.as_ref().map_or((FB_WIDTH, FB_HEIGHT), |core| {
            if core.vs_frame.is_empty() {
                core.bus.ppu.vt369_dimensions()
            } else {
                (2 * FB_WIDTH, FB_HEIGHT)
            }
        })
    }

    /// Borrows a native frame. VT369 resolution changes publish at frame completion,
    /// composite NTSC/PAL modes publish a 512×240 decoded frame, and the VS.
    /// DualSystem publishes both 256×240 screens side by side.
    pub fn frame_view(&self) -> FrameView<'_> {
        if self.composite_active {
            if let Some(decoder) = self.composite_decoder.as_ref() {
                return FrameView {
                    pixels: decoder.pixels(),
                    width: COMPOSITE_WIDTH as u32,
                    height: COMPOSITE_HEIGHT as u32,
                    pitch_pixels: COMPOSITE_WIDTH as u32,
                };
            }
        }
        let (width, height) = self.framebuffer_size();
        let ppu = &self.bus().ppu;
        let pixels: &[u32] = match ppu.vt369_video() {
            _ if !self.core().vs_frame.is_empty() => &self.core().vs_frame,
            Some(video) if video.frame_hires => &video.published,
            _ => &ppu.framebuffer[..],
        };
        FrameView {
            pixels,
            width: width as u32,
            height: height as u32,
            pitch_pixels: width as u32,
        }
    }

    /// True when the active media supports 2C02/2C07 composite video synthesis.
    pub fn supports_composite(&self) -> bool {
        self.nsf.is_none()
            && self.machine.as_ref().is_some_and(|core| {
                let data = &core.bus.cart.data;
                core.bus.playchoice_frames.is_none()
                    && core.bus.ppu.shutter.is_none()
                    && data.console_type != 1
                    && !data.console_kind.is_vt()
                    && core.bus.ppu.vt369_video().is_none()
            })
    }

    /// True when composite video synthesis is both supported and enabled.
    pub fn can_use_composite(&self) -> bool {
        self.config.composite_mode != CompositeVideoMode::Off && self.supports_composite()
    }

    /// Re-decodes the current raw PPU output into the composite framebuffer
    /// (or disables it when `composite_mode == Off` or media is RGB/VT/NSF).
    pub fn refresh_composite_frame(&mut self) {
        if !self.can_use_composite() {
            self.composite_active = false;
            return;
        }
        let mode = self.config.composite_mode;
        let merge_fields = self.config.composite_merge_fields;
        let color_settings = self.config.color_settings;
        let core = self.machine.as_ref().expect("machine");
        let machine = core.bus.machine;
        let phase = core.bus.ppu.composite_phase;
        let prev_phase = core.bus.ppu.prev_composite_phase;
        let decoder = self.composite_decoder.get_or_insert_with(CompositeDecoder::new);
        decoder.decode_with_settings(
            &core.bus.ppu.raw_pixels,
            mode,
            machine,
            phase,
            prev_phase,
            merge_fields,
            color_settings,
        );
        self.composite_active = true;
    }

    /// Returns `(composite_phase, prev_composite_phase)` for the active PPU.
    pub fn composite_phases(&self) -> (u8, u8) {
        self.machine.as_ref().map_or((0, 0), |core| {
            (core.bus.ppu.composite_phase, core.bus.ppu.prev_composite_phase)
        })
    }

    /// Restores `(composite_phase, prev_composite_phase)` after loading a snapshot.
    pub fn set_composite_phases(&mut self, phase: u8, prev_phase: u8) {
        if let Some(core) = self.machine.as_mut() {
            core.bus.ppu.composite_phase = phase % 12;
            core.bus.ppu.prev_composite_phase = prev_phase % 12;
        }
    }

    /// Serializes host-local APU resampler, high-pass, DMC pop-reduction, and
    /// stereo delay history for rollback frontends.
    pub fn save_audio_mixer_state(&self) -> Vec<u8> {
        let Some(core) = self.machine.as_ref() else {
            return Vec::new();
        };
        core.bus.apu.save_mixer_history()
    }

    /// Validates an opaque buffer previously produced by [`Emulator::save_audio_mixer_state`].
    pub fn validate_audio_mixer_state(data: &[u8]) -> bool {
        crate::apu::Apu::validate_mixer_history(data)
    }

    /// Restores host-local APU resampler, high-pass, and stereo delay history.
    pub fn load_audio_mixer_state(&mut self, data: &[u8]) -> bool {
        let Some(core) = self.machine.as_mut() else {
            return false;
        };
        core.bus.apu.load_mixer_history(data)
    }

    /// Updates the composite video simulation settings and refreshes the current frame.
    pub fn set_composite_video(&mut self, mode: CompositeVideoMode, merge_fields: bool) {
        self.set_composite_video_with_render(mode, merge_fields, true);
    }

    /// Updates composite video settings, optionally deferring waveform decoding
    /// until the next visible frame when the frontend disables video output.
    pub fn set_composite_video_with_render(
        &mut self,
        mode: CompositeVideoMode,
        merge_fields: bool,
        render: bool,
    ) {
        self.config.composite_mode = mode;
        self.config.composite_merge_fields = merge_fields;
        if render {
            self.refresh_composite_frame();
        } else if !self.can_use_composite() {
            self.composite_active = false;
        }
    }

    /// Applies a host palette to the active PPU (and VS peer) and refreshes the
    /// current visible frame so paused viewers update immediately.
    pub fn set_palette(&mut self, palette: Palette) {
        self.set_palette_with_render(palette, true);
    }

    /// Applies a host palette, optionally deferring visible-frame recoloring.
    pub fn set_palette_with_render(&mut self, palette: Palette, render: bool) {
        let Some(core) = self.machine.as_mut() else {
            return;
        };
        let changed = core.bus.ppu.palette != palette
            || core.bus.ppu.needs_palette_sync()
            || core
                .vs_peer
                .as_deref()
                .is_some_and(|peer| peer.bus.ppu.needs_palette_sync());
        core.bus.ppu.set_palette(palette);
        if let Some(peer) = core.vs_peer.as_deref_mut() {
            peer.bus.ppu.set_palette(palette);
        }
        if changed && render {
            self.refresh_visible_frame();
        }
    }

    /// Applies picture-color and composite-signal tuning parameters and
    /// immediately refreshes the visible frame (RGB, VS Dual, or Composite).
    pub fn set_color_settings(&mut self, settings: VideoColorSettings) {
        self.set_color_settings_with_render(settings, true);
    }

    /// Applies picture-color and composite-signal tuning parameters, optionally
    /// deferring visible-frame recoloring and composite re-decoding.
    pub fn set_color_settings_with_render(&mut self, settings: VideoColorSettings, render: bool) {
        let clamped = settings.clamped();
        let config_changed = self.config.color_settings != clamped;
        self.config.color_settings = clamped;
        let Some(core) = self.machine.as_mut() else {
            return;
        };
        let ppu_changed = core.bus.ppu.color_settings() != clamped;
        core.bus.ppu.set_color_settings(clamped);
        if let Some(peer) = core.vs_peer.as_deref_mut() {
            peer.bus.ppu.set_color_settings(clamped);
        }
        if (config_changed || ppu_changed) && render {
            self.refresh_visible_frame();
        }
    }

    fn refresh_visible_frame(&mut self) {
        if self.nsf.is_some() {
            return;
        }
        if let Some(core) = self.machine.as_mut() {
            let data = &core.bus.cart.data;
            let console_type = data.console_type;
            let is_playchoice = data.console_kind == crate::rom::ConsoleKind::PlayChoice10;
            let vs_ppu_model = data.vs_ppu_model;
            core.bus
                .ppu
                .recolor_from_raw(console_type, is_playchoice, vs_ppu_model);
            if let Some(peer) = core.vs_peer.as_deref_mut() {
                let pdata = &peer.bus.cart.data;
                peer.bus.ppu.recolor_from_raw(
                    pdata.console_type,
                    pdata.console_kind == crate::rom::ConsoleKind::PlayChoice10,
                    pdata.vs_ppu_model,
                );
            }
            core.refresh_vs_frame();
        }
        self.refresh_composite_frame();
    }

    /// Supplies the optional 4 KiB VT369-00.BIN firmware, or clears it with None.
    /// A cartridge's embedded 4 KiB firmware takes precedence.
    pub fn set_vt369_bios(&mut self, bios: Option<&[u8]>) -> EmuResult<()> {
        let bios = bios
            .map(|bytes| {
                <&[u8; BIOS_SIZE]>::try_from(bytes)
                    .copied()
                    .map_err(|_| EmuError::invalid_rom("VT369 BIOS must be exactly 4096 bytes."))
            })
            .transpose()?;
        self.vt369_bios = bios.map(Arc::new);
        if let Some(core) = &mut self.machine {
            core.bus.set_vt369_bios(self.vt369_bios.clone());
        }
        Ok(())
    }

    /// Applies the VT03/VT09 Y/C palette curve to subsequent pixels and future loads.
    pub fn set_vt03_palette_style(&mut self, style: Vt03PaletteStyle) {
        self.config.vt03_palette_style = style;
        if let Some(core) = &mut self.machine {
            core.bus
                .ppu
                .set_vt03_palette_style(style, core.bus.cart.data.submapper);
        }
    }

    /// Applies the VT32 RGB444 correction to subsequent pixels and future loads.
    pub fn set_vt32_remove_blueish_cast(&mut self, enabled: bool) {
        self.config.vt32_remove_blueish_cast = enabled;
        if let Some(core) = &mut self.machine {
            core.bus.ppu.set_vt32_remove_blueish_cast(enabled);
        }
    }

    fn configure_vt(&self, bus: &mut Bus) {
        let config = &self.config;
        bus.ppu
            .set_vt03_palette_style(config.vt03_palette_style, bus.cart.data.submapper);
        bus.ppu
            .set_vt32_remove_blueish_cast(config.vt32_remove_blueish_cast);
        bus.configure_vt369(self.vt369_bios.clone(), config.vt369_sound_mode);
    }

    /// Selects the sound CPU implementation for the current and future VT369 machines.
    pub fn set_vt369_sound_mode(&mut self, mode: Vt369SoundMode) {
        self.config.vt369_sound_mode = mode;
        if let Some(core) = &mut self.machine {
            core.bus.configure_vt369(self.vt369_bios.clone(), mode);
        }
    }

    /// Completed frames since power-on.
    pub fn frame_count(&self) -> i64 {
        self.bus().ppu.frame_count
    }

    /// Cumulative frames completed without any CPU read of an input port.
    pub fn lag_count(&self) -> u64 {
        self.machine
            .as_ref()
            .map(|c| c.bus.input.lag_count())
            .unwrap_or(0)
    }

    /// True if the most recently completed frame had no CPU input poll.
    pub fn last_frame_lagged(&self) -> bool {
        self.machine
            .as_ref()
            .map(|c| c.bus.input.last_frame_lagged())
            .unwrap_or(false)
    }

    /// Resets the cumulative lag frame counter to zero.
    pub fn reset_lag_count(&mut self) {
        if let Some(core) = self.machine.as_mut() {
            core.bus.input.reset_lag_count();
        }
    }

    /// Enables or disables instruction tracing.
    pub fn set_trace_enabled(&mut self, enabled: bool) {
        if let Some(core) = self.machine.as_mut() {
            core.cpu.trace_enabled = enabled;
        }
    }

    /// True when instruction tracing is enabled.
    pub fn trace_enabled(&self) -> bool {
        self.machine
            .as_ref()
            .map(|c| c.cpu.trace_enabled)
            .unwrap_or(false)
    }

    /// Loads any supported media image from a file.
    pub fn load_rom(&mut self, path: &str) -> EmuResult<()> {
        if has_extension(path, "studybox") {
            return self.load_study_box(path);
        }
        let raw = loader::read_rom_bytes(std::path::Path::new(path))?;
        if is_nsf_bytes(&raw) {
            return self.load_nsf_from_bytes(&raw, path);
        }
        if raw.starts_with(b"STBX") {
            return self.load_study_box_from_bytes(&raw, path);
        }
        self.save_battery();
        if is_fds_bytes(&raw, path) {
            let bios = self.fds_bios_bytes(path)?;
            let cart = loader::load_fds_with_battery(
                &raw,
                path,
                &bios,
                self.config.load_battery_from_disk,
            )?;
            return self.install_cart(cart);
        }
        if crate::rom::unif::is_unif(&raw) {
            let cart =
                loader::load_unif_with_battery(&raw, path, self.config.load_battery_from_disk)?;
            return self.install_cart(cart);
        }
        let data = if self.config.auto_patch {
            crate::rom::patcher::try_auto_patch(&raw, path)?
        } else {
            raw
        };
        let cart =
            loader::load_from_bytes_with_battery(&data, path, self.config.load_battery_from_disk)?;
        self.install_cart(cart)
    }

    /// Loads any supported in-memory media image, keeping the supplied path.
    pub fn load_rom_from_bytes(&mut self, data: &[u8], path: &str) -> EmuResult<()> {
        self.load_rom_from_bytes_with_save_path(data, path, None)
    }

    /// A supplied save path belongs to this cartridge only, including across resets.
    pub fn load_rom_from_bytes_with_save_path(
        &mut self,
        data: &[u8],
        path: &str,
        save_path: Option<std::path::PathBuf>,
    ) -> EmuResult<()> {
        let raw = loader::unpack_zip(data, std::path::Path::new(path))?;
        if is_nsf_bytes(&raw) {
            self.load_nsf_from_bytes(&raw, path)?;
            self.bus_mut().cart.data.save_path = save_path;
            return Ok(());
        }
        if raw.starts_with(b"STBX") {
            return self.load_study_box_with_save_path(&raw, path, save_path);
        }
        self.save_battery();
        let mut cart = if is_fds_bytes(&raw, path) {
            let bios = self.fds_bios_bytes(path)?;
            loader::load_fds_with_battery(&raw, path, &bios, false)?
        } else if crate::rom::unif::is_unif(&raw) {
            loader::load_unif_with_battery(&raw, path, false)?
        } else {
            loader::load_from_bytes_with_battery(&raw, path, false)?
        };
        cart.data.save_path = save_path;
        if self.config.load_battery_from_disk {
            cart.load_battery_if_present()?;
        }
        self.install_cart(cart)
    }

    fn nsf_machine(&self, player: &NsfPlayer) -> Machine {
        match self.config.region_mode {
            1 => Machine::Ntsc,
            2 => Machine::Pal,
            3 => Machine::Dendy,
            _ => player.machine(),
        }
    }

    /// Loads an NSF/NSFE music file.
    pub fn load_nsf(&mut self, path: &str) -> EmuResult<()> {
        let raw = loader::read_rom_bytes(std::path::Path::new(path))?;
        self.load_nsf_from_bytes(&raw, path)
    }

    /// Loads an NSF/NSFE music image without requiring a disk path.
    pub fn load_nsf_from_bytes(&mut self, raw: &[u8], path: &str) -> EmuResult<()> {
        let player = NsfPlayer::new(raw)?;
        self.save_battery();
        let header = player.header.clone();
        let data = player.data.clone();

        let cart_data = crate::rom::CartData {
            rom_path: path.to_string(),
            mapper_number: 0,
            ..crate::rom::CartData::default()
        };
        let mapper = crate::media::nsf::MapperNsf::new(data, header.clone());
        let cart = crate::rom::Cartridge::new(cart_data, Box::new(mapper));
        let mut bus = Bus::new(cart, None, Machine::Ntsc);
        bus.set_machine(self.nsf_machine(&player));
        bus.cart.mapper.set_machine_hint(bus.machine);
        player.header.metadata.apply_mix(&mut bus.apu.channel_volumes);
        self.machine = Some(MachineCore::new(bus));
        self.nsf = Some(player);
        self.rewind.clear();
        Ok(())
    }

    /// Patches one byte of the NSF data image in both the player copy and the
    /// Live mapper image.
    pub fn set_nsf_data_byte(&mut self, index: usize, value: u8) {
        if let Some(nsf) = self.nsf.as_mut() {
            if index < nsf.data.len() {
                nsf.data[index] = value;
            }
        }
        if let Some(machine) = self.machine.as_mut() {
            if let Some(rom) = machine.bus.cart.mapper.nsf_rom_mut() {
                if index < rom.len() {
                    rom[index] = value;
                }
            }
        }
    }

    /// True during NSF playback.
    pub fn is_nsf(&self) -> bool {
        self.nsf.is_some()
    }

    /// Opens cassette media as a game using the configured mapper-186 BIOS.
    pub fn load_study_box(&mut self, path: &str) -> EmuResult<()> {
        let raw = loader::read_rom_bytes(std::path::Path::new(path))?;
        self.load_study_box_from_bytes(&raw, path)
    }

    /// Opens an in-memory STBX cassette using the configured mapper-186 BIOS.
    pub fn load_study_box_from_bytes(&mut self, raw: &[u8], path: &str) -> EmuResult<()> {
        self.load_study_box_with_save_path(raw, path, None)
    }

    fn load_study_box_with_save_path(
        &mut self,
        raw: &[u8],
        path: &str,
        save_path: Option<std::path::PathBuf>,
    ) -> EmuResult<()> {
        let tape = crate::media::studybox::StudyBoxTape::parse(raw, path)?;
        if self.config.study_box_bios_path.trim().is_empty() {
            return Err(EmuError::MissingBios(
                "Select the Study Box BIOS ROM in the settings before opening a cassette."
                    .to_string(),
            ));
        }
        let bios = self.config.study_box_bios_path.clone();
        let data = loader::read_rom_bytes(std::path::Path::new(&bios))?;
        let mut cart = loader::load_from_bytes_with_battery(
            &data,
            &bios,
            self.config.load_battery_from_disk && save_path.is_none(),
        )?;
        if cart.data.mapper_number != 186 {
            return Err(EmuError::invalid_rom(
                "The configured Study Box BIOS ROM must use mapper 186.",
            ));
        }
        // Validate both files before replacing the running machine.
        cart.mapper.insert_study_box_tape(Some(tape));
        cart.data.rom_path = path.to_string();
        if save_path.is_some() {
            cart.data.save_path = save_path;
            if self.config.load_battery_from_disk {
                cart.load_battery_if_present()?;
            }
        }
        self.save_battery();
        self.install_cart(cart)
    }

    /// Inserts decoded Study Box media, then power-cycles the BIOS.
    pub fn load_study_box_tape(&mut self, path: &str) -> EmuResult<()> {
        if self.nsf.is_some() || !self.is_study_box() {
            return Err(EmuError::invalid_rom(
                "Open the mapper 186 Study Box BIOS first.",
            ));
        }
        let tape = crate::media::studybox::StudyBoxTape::load(std::path::Path::new(path))?;
        let machine = self.machine.as_mut().expect("machine");
        machine.bus.cart.mapper.insert_study_box_tape(Some(tape));
        self.reset();
        self.rewind.clear();
        Ok(())
    }

    /// Ejects the mounted Study Box cassette.
    pub fn eject_study_box_tape(&mut self) {
        if !self.is_study_box() {
            return;
        }
        let machine = self.machine.as_mut().expect("machine");
        machine.bus.cart.mapper.insert_study_box_tape(None);
        self.reset();
        self.rewind.clear();
    }

    /// True when a mapper-186 Study Box BIOS is loaded.
    pub fn is_study_box(&self) -> bool {
        self.machine
            .as_ref()
            .map(|m| m.bus.cart.data.mapper_number == 186)
            .unwrap_or(false)
    }

    /// True when a Study Box cassette is currently mounted.
    pub fn has_study_box_tape(&self) -> bool {
        self.machine
            .as_ref()
            .and_then(|m| m.bus.cart.mapper.study_box_tape())
            .is_some()
    }

    /// Loads an FDS image with the configured (or adjacent `disksys.rom`) BIOS.
    pub fn load_fds(&mut self, path: &str) -> EmuResult<()> {
        let raw = loader::read_rom_bytes(std::path::Path::new(path))?;
        let bios = self.fds_bios_bytes(path)?;
        let cart =
            loader::load_fds_with_battery(&raw, path, &bios, self.config.load_battery_from_disk)?;
        self.save_battery();
        self.install_cart(cart)
    }

    /// Resolves the FDS BIOS bytes: the configured path, then `disksys.rom`
    /// next to the image, then next to the executable.
    fn fds_bios_bytes(&self, path: &str) -> EmuResult<Vec<u8>> {
        let configured = self.config.fds_bios_path.clone();
        if !configured.trim().is_empty() {
            return Ok(std::fs::read(configured)?);
        }
        let beside = std::path::Path::new(path)
            .parent()
            .map(|d| d.join("disksys.rom"))
            .unwrap_or_else(|| std::path::PathBuf::from("disksys.rom"));
        if beside.exists() {
            return Ok(std::fs::read(beside)?);
        }
        let exe = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join("disksys.rom")))
            .unwrap_or_else(|| std::path::PathBuf::from("disksys.rom"));
        if exe.exists() {
            return Ok(std::fs::read(exe)?);
        }
        Err(EmuError::invalid_rom(
            "FDS requires an 8192-byte BIOS. Configure disksys.rom in the settings.",
        ))
    }

    /// True when an FDS image is open.
    pub fn is_fds(&self) -> bool {
        self.machine
            .as_ref()
            .map(|m| m.bus.cart.data.mapper_number == 20)
            .unwrap_or(false)
    }

    /// FDS side count, current/pending side and write-protect state.
    pub fn fds_info(&self) -> Option<(usize, i32, i32, bool)> {
        let machine = self.machine.as_ref()?;
        if machine.bus.cart.data.mapper_number != 20 {
            return None;
        }
        let mapper = machine.bus.cart.mapper.as_ref();
        let (current, pending) = mapper.fds_side_state();
        Some((
            mapper.side_count(),
            current,
            pending,
            mapper.fds_write_protected(),
        ))
    }

    /// Changes the FDS write-protect switch without rebuilding the machine.
    pub fn set_fds_write_protected(&mut self, value: bool) {
        if let Some(machine) = self.machine.as_mut() {
            machine.bus.cart.mapper.set_fds_write_protected(value);
        }
    }

    /// Selects a 1-based NSF song and schedules its init routine.
    pub fn nsf_select_song(&mut self, song: i32) {
        if let Some(nsf) = self.nsf.as_mut() {
            nsf.select_song(song);
        }
    }

    /// Replaces the active cartridge cheat list.
    pub fn set_cheats(&mut self, cheats: Vec<crate::rom::Cheat>) {
        if let Some(machine) = self.machine.as_mut() {
            machine.bus.cart.data.cheats = cheats;
        }
    }

    /// Inserts an FDS side.
    pub fn insert_fds_disk(&mut self, side: i32) -> EmuResult<()> {
        if !self.is_fds() {
            return Err(EmuError::invalid_rom("Open an FDS image first."));
        }
        let machine = self.machine.as_mut().expect("machine");
        machine.bus.cart.mapper.insert_fds_disk(side)?;
        self.rewind.clear();
        Ok(())
    }

    /// Ejects the FDS disk.
    pub fn eject_fds_disk(&mut self) {
        if let Some(machine) = self.machine.as_mut() {
            machine.bus.cart.mapper.eject_fds_disk();
        }
        self.rewind.clear();
    }

    /// Changes to another FDS side after an observable ejection delay.
    pub fn change_fds_disk(&mut self, side: i32) -> EmuResult<()> {
        if !self.is_fds() {
            return Err(EmuError::invalid_rom("Open an FDS image first."));
        }
        let machine = self.machine.as_mut().expect("machine");
        machine.bus.cart.mapper.change_fds_disk(side)?;
        self.rewind.clear();
        Ok(())
    }

    /// Switches to the next FDS side in circular order (`0 -> 1 -> ... -> 0`).
    pub fn switch_next_fds_side(&mut self) -> EmuResult<i32> {
        let Some((count, current, pending, _)) = self.fds_info() else {
            return Err(EmuError::invalid_rom("Open an FDS image first."));
        };
        if count == 0 {
            return Err(EmuError::invalid_rom("FDS image has no disk sides."));
        }
        let active = if pending >= 0 { pending } else { current };
        let next = if active < 0 {
            0
        } else {
            ((active as usize + 1) % count) as i32
        };
        self.change_fds_disk(next)?;
        Ok(next)
    }

    /// True while the FDS disk drive is actively reading/writing or cycling a disk swap.
    pub fn is_fds_loading(&self) -> bool {
        self.machine
            .as_ref()
            .is_some_and(|m| m.bus.cart.mapper.fds_is_loading())
    }

    /// True while the FDS disk drive is writing to the disk image.
    pub fn is_fds_writing(&self) -> bool {
        self.machine
            .as_ref()
            .is_some_and(|m| m.bus.cart.mapper.fds_is_writing())
    }

    /// Enables or disables automatic FDS disk-side switching.
    pub fn set_fds_auto_insert(&mut self, enabled: bool) {
        self.config.fds_auto_insert_disk = enabled;
        if let Some(machine) = self.machine.as_mut() {
            machine.bus.cart.mapper.set_fds_auto_insert(enabled);
        }
    }

    /// Loads a UNIF image from a file.
    pub fn load_unif(&mut self, path: &str) -> EmuResult<()> {
        self.save_battery();
        let raw = loader::read_rom_bytes(std::path::Path::new(path))?;
        let cart = loader::load_unif_with_battery(&raw, path, self.config.load_battery_from_disk)?;
        self.install_cart(cart)
    }

    fn install_cart(&mut self, mut cart: Cartridge) -> EmuResult<()> {
        // Validate the selected firmware before replacing the running machine.
        let gg = self.load_pass_through(&mut cart)?;
        let mut bus = Bus::new(cart, gg, Machine::Ntsc);
        bus.ppu.set_color_settings(self.config.color_settings);
        self.configure_vt(&mut bus);
        self.configure_epsm(&mut bus);
        self.nsf = None;
        self.machine = Some(MachineCore::new(bus));
        let machine = self.resolve_machine();
        self.core_mut().bus.set_machine(machine);
        self.core_mut().bus.cart.mapper.set_machine_hint(machine);
        let auto_insert = self.config.fds_auto_insert_disk;
        self.core_mut().bus.cart.mapper.set_fds_auto_insert(auto_insert);
        self.connect_devices();
        if let Some(dip) = self.config.dip_switch {
            self.set_dip_switch(dip);
        }
        self.power_on();
        self.apply_power_up_alignment();
        self.composite_active = false;
        self.rewind.clear();
        Ok(())
    }

    fn load_pass_through(&self, cart: &mut Cartridge) -> EmuResult<Option<GameGenieBios>> {
        cart.data.plug_through = None;
        if self.config.enable_game_genie
            && cart.data.console_kind == crate::rom::ConsoleKind::Standard
        {
            cart.data.plug_through = crate::rom::plug_through::PlugThrough::load(
                std::path::Path::new(&self.config.game_genie_bios_path),
                cart.data.mapper_number == 20,
            )?;
        }
        if !self.config.enable_game_genie
            || cart.data.plug_through.is_some()
            || matches!(
                cart.data.console_kind,
                crate::rom::ConsoleKind::Um6578 | crate::rom::ConsoleKind::PlayChoice10
            )
            || cart.data.console_type == 1
            || cart.data.console_kind.is_vt()
            || matches!(cart.data.mapper_number, 20 | 186)
        {
            return Ok(None);
        }
        GameGenieBios::load(std::path::Path::new(&self.config.game_genie_bios_path)).map(Some)
    }

    fn configure_epsm(&self, bus: &mut Bus) {
        if let Some(epsm) = &mut bus.epsm {
            epsm.load_firmware(
                &self.config.epsm_adpcm_rom_path,
                &bus.cart.data.rom_path,
            );
        }
    }

    fn resolve_machine(&self) -> Machine {
        match self.config.region_mode {
            1 => Machine::Ntsc,
            2 => Machine::Pal,
            3 => Machine::Dendy,
            _ => match self.cart().data.tv_system {
                1 => Machine::Pal,
                3 => Machine::Dendy,
                _ => Machine::Ntsc,
            },
        }
    }

    /// Current host DIP switch value for the loaded cartridge.
    pub fn dip_switch(&self) -> u8 {
        self.machine
            .as_ref()
            .map(|m| m.bus.cart.data.dip_switch)
            .unwrap_or(0)
    }

    /// True when the loaded cartridge is configured as a VS System cabinet.
    pub fn is_vs_system(&self) -> bool {
        self.machine.as_ref().is_some_and(|m| {
            let data = &m.bus.cart.data;
            data.console_type == 1 || matches!(data.input_device, 4..=7)
        })
    }

    /// Remaining single-screen PlayChoice-10 time in seconds.
    pub fn playchoice_seconds(&self) -> Option<u32> {
        let bus = &self.machine.as_ref()?.bus;
        Some((f64::from(bus.playchoice_frames?) / bus.machine.frame_rate()).ceil() as u32)
    }

    /// Pulses VS System coin slot 1 (`slot == 0`) or slot 2 (`slot != 0`).
    pub fn insert_vs_coin(&mut self, slot: u8) {
        if self.machine.is_none() {
            return;
        }
        let bus = self.bus_mut();
        if let Some(frames) = &mut bus.playchoice_frames {
            *frames = frames.saturating_add((bus.machine.frame_rate() * 180.0).floor() as u32);
            return;
        }
        let has_coin = self.is_vs_system() || self.cart().data.mapper_number == 124;
        if !has_coin {
            return;
        }
        if slot == 0 {
            self.vs_coin_frames = 4;
            self.core_mut().bus.input.vs_coin = true;
        } else {
            self.vs_coin2_frames = 4;
            self.core_mut().bus.input.vs_coin2 = true;
        }
    }

    /// Pulses the VS System cabinet service button (`$4016` bit 2).
    pub fn press_vs_service_button(&mut self) {
        if !self.is_vs_system() {
            return;
        }
        self.vs_service_frames = 4;
        self.core_mut().bus.input.vs_service = true;
    }

    /// Reconnects the configured controller-port devices on the current bus.
    fn connect_devices(&mut self) {
        let bus = &mut self.machine.as_mut().expect("machine").bus;
        bus.input.connect_devices(
            &bus.cart.data, &self.config.port1_device, &self.config.port2_device,
            self.config.expansion_device, self.config.load_battery_from_disk,
        );
        // These VS cabinets hold a protection input high even when the
        // frontend has never submitted a controller packet.
        if matches!(bus.cart.data.vs_hardware_type, 4 | 6) {
            self.apply_controller_buttons();
        }
        self.sync_mat_buttons();
    }

    /// Public hook so the UI can hot-swap controller devices.
    pub fn reconnect_devices(&mut self) {
        if self.machine.is_some() {
            self.connect_devices();
        }
    }

    pub fn has_tape(&self) -> bool {
        self.machine.as_ref().is_some_and(|core| core.bus.input.has_tape())
    }

    pub fn tape_status(&self) -> TapeStatus {
        self.machine.as_ref().map_or(TapeStatus::Stopped, |core| core.bus.input.tape_status())
    }

    pub fn play_tape(&mut self, image: TapeImage) -> EmuResult<()> {
        self.require_tape()?;
        self.clear_rewind();
        self.bus_mut().input.play_tape(image);
        Ok(())
    }

    pub fn record_tape(&mut self) -> EmuResult<()> {
        self.require_tape()?;
        self.clear_rewind();
        self.bus_mut().input.record_tape();
        Ok(())
    }

    pub fn recording_tape(&self) -> Option<&TapeImage> {
        self.machine.as_ref()?.bus.input.recording_tape()
    }

    pub fn stop_tape(&mut self) -> Option<TapeImage> {
        self.machine.as_mut()?.bus.input.stop_tape()
    }

    fn require_tape(&self) -> EmuResult<()> {
        if self.has_tape() {
            Ok(())
        } else {
            Err(EmuError::Unsupported("No tape interface connected.".to_owned()))
        }
    }

    /// True when the cartridge or expansion port exposes a barcode reader.
    pub fn has_barcode_reader(&self) -> bool {
        self.machine
            .as_ref()
            .is_some_and(|machine| {
                machine.bus.cart.mapper.has_barcode_reader() || machine.bus.input.has_barcode_reader()
            })
    }

    /// Starts a transfer, preferring the cartridge reader when both are present.
    pub fn set_barcode(&mut self, code: &str) -> bool {
        self.machine
            .as_mut()
            .is_some_and(|machine| {
                machine.bus.cart.mapper.set_barcode(code) || machine.bus.input.set_barcode(code)
            })
    }

    fn fill_ram(&mut self) {
        let mode = self.config.initial_ram_mode;
        let bus = &mut self.machine.as_mut().expect("loaded machine").bus;
        let len = bus.ram_len();
        let ram = &mut bus.ram[..len];
        match mode {
            1 => ram.fill(0xFF),
            2 => self.ram_rng.fill(ram),
            _ => ram.fill(0),
        }
    }

    /// Applies board-provided power-on CPU RAM images (copier trainers).
    fn install_power_on_ram(&mut self) {
        let bus = self.bus_mut();
        for &(addr, value) in bus.cart.mapper.power_on_ram_pokes() {
            bus.ram[(addr & bus.ram_mask) as usize] = value;
        }
    }

    fn power_on(&mut self) {
        self.vs_coin_frames = 0;
        self.vs_coin2_frames = 0;
        self.vs_service_frames = 0;
        self.composite_active = false;
        {
            let bus = &mut self.core_mut().bus;
            bus.input.vs_coin = false;
            bus.input.vs_coin2 = false;
            bus.input.vs_service = false;
            bus.vs_protection_counter = 0;
            bus.vs_xev_select = false;
        }
        self.fill_ram();
        self.install_power_on_ram();
        {
            let core = self.core_mut();
            core.cpu.a = 0;
            core.cpu.x = 0;
            core.cpu.y = 0;
            // hardware power-on: S = 0; the reset sequence then decrements it by
            // 3 (no stack writes) leaving $FD; P = $34
            core.cpu.s = 0x00;
            core.cpu.set_p(0x34);
            core.cpu.pc = 0;
            core.cpu.cycle = 0;
        }
        {
            let MachineCore { cpu, bus, .. } = self.machine.as_mut().unwrap();
            cpu.reset(bus);
        }
        let entry = {
            let core = self.core();
            core.bus.cart.mapper.hard_reset_pc(&core.bus.cart.data)
        };
        if let Some(pc) = entry {
            self.core_mut().cpu.pc = pc;
        }
        if self.core().bus.cart.data.trainer {
            let trainer = self.core().bus.cart.data.trainer_data.clone();
            self.core_mut().bus.cart.load_trainer(&trainer);
        }
        self.core_mut().start_vs_peer();
    }

    fn apply_power_up_alignment(&mut self) {
        match self.config.power_up_alignment {
            1 => {
                let scanline = (self.ram_rng.next_u64() % 240) as i32;
                let dot = (self.ram_rng.next_u64() % 341) as i32;
                let ppu = &mut self.core_mut().bus.ppu;
                ppu.scanline = scanline;
                ppu.dot = dot;
            }
            2 => {
                self.alignment_counter += 1;
                let counter = self.alignment_counter;
                let ppu = &mut self.core_mut().bus.ppu;
                ppu.scanline = ((counter * 13) % 240) as i32;
                ppu.dot = ((counter * 297) % 341) as i32;
            }
            _ => {}
        }
    }

    /// Saves the battery payload (best effort).
    pub fn save_battery(&self) {
        if self.config.auto_save_battery {
            let _ = self.save_battery_disk();
        }
    }

    pub fn has_peripheral_storage(&self) -> bool {
        self.machine.as_ref().is_some_and(|core| core.bus.input.has_peripheral_storage())
    }

    /// Flushes the cartridge battery and connected or recently unplugged storage.
    pub fn save_battery_disk(&self) -> EmuResult<()> {
        if let Some(core) = &self.machine {
            core.bus.cart.try_save_battery()?;
        }
        self.save_peripheral_storage_disk()
    }

    pub fn save_peripheral_storage_disk(&self) -> EmuResult<()> {
        if let Some(core) = &self.machine {
            core.bus.input.save_peripheral_storage(&core.bus.cart.data)?;
        }
        Ok(())
    }

    /// Unloads media after applying the configured battery-save policy.
    pub fn unload(&mut self) {
        self.save_battery();
        self.clear_media();
    }

    pub fn try_unload(&mut self) -> EmuResult<()> {
        if self.config.auto_save_battery {
            self.save_battery_disk()?;
        }
        self.clear_media();
        Ok(())
    }

    fn clear_media(&mut self) {
        self.machine = None;
        self.nsf = None;
        self.rewind.clear();
        self.vs_coin_frames = 0;
        self.vs_coin2_frames = 0;
        self.vs_service_frames = 0;
        self.composite_active = false;
        self.buttons1 = 0;
        self.buttons2 = 0;
    }

    /// Hard reset (power cycle): fresh machine, RAM re-initialized.
    pub fn reset(&mut self) {
        if let Some(player) = &self.nsf {
            let machine = self.nsf_machine(player);
            self.nsf_select_song(player.current_song);
            self.bus_mut().set_machine(machine);
            self.bus_mut().cart.mapper.set_machine_hint(machine);
            return;
        }
        self.save_battery();
        let Some(old) = self.machine.take() else {
            return;
        };
        let mut cart = old.bus.cart;
        cart.data.mirroring = old.bus.power_on_mirroring;
        cart.clear_volatile_ram();
        let old_input = old.bus.input;
        // A power cycle also picks up a changed device or disabled BIOS.
        let gg = self.load_pass_through(&mut cart).ok().flatten();
        let mut bus = Bus::new(cart, gg, Machine::Ntsc);
        bus.ppu.set_color_settings(self.config.color_settings);
        self.configure_vt(&mut bus);
        self.configure_epsm(&mut bus);
        self.machine = Some(MachineCore::new(bus));
        let machine = self.resolve_machine();
        self.core_mut().bus.set_machine(machine);
        self.core_mut().bus.cart.mapper.set_machine_hint(machine);
        self.core_mut().bus.input.preserve_media(old_input);
        self.connect_devices();
        let auto_insert = self.config.fds_auto_insert_disk;
        self.core_mut().bus.cart.mapper.set_fds_auto_insert(auto_insert);
        if let Some(dip) = self.config.dip_switch {
            self.set_dip_switch(dip);
        }
        self.power_on();
        self.apply_power_up_alignment();
        self.rewind.clear();
    }

    /// Soft reset (reset button), preserving RAM.
    pub fn soft_reset(&mut self) {
        if let Some(player) = &mut self.nsf {
            player.select_song(player.current_song);
            return;
        }
        let Some(core) = self.machine.as_mut() else {
            return;
        };
        core.bus.apu.soft_reset();
        if let Some(epsm) = &mut core.bus.epsm {
            epsm.reset();
            core.bus.apu.clear_epsm_mix();
        }
        core.bus.ppu.soft_reset();
        core.bus.input.clear_frame_poll();
        core.bus.reset_um6578();
        if let Some(device) = &mut core.bus.cart.data.plug_through {
            device.reset(false);
        }
        core.bus.vs_protection_counter = 0;
        core.bus.vs_xev_select = false;
        core.bus.cart.reset();
        let restart = crate::mappers::families::ffe::interrupted_trainer(core);
        core.bus.reset_vt(false);
        for addr in core.bus.cart.mapper.reset_cpu_ram_pokes() {
            core.bus.ram[(*addr & core.bus.ram_mask) as usize] = 0;
        }
        // `/RESET` also clears the CPU's external IRQ latch; the board's
        // counters and enable bits are not reset.
        core.bus.cart.mapper.clear_irq_line();
        if let Some(gg) = core.bus.game_genie.as_mut() {
            gg.reset();
        }
        core.cpu.reset(&mut core.bus);
        if let Some(pc) = restart {
            core.cpu.pc = pc;
        }
        core.reset_vs_peer();
    }

    /// Applies a host DIP-switch value to the board.
    ///
    /// Mirrors the copier/DIP handling of multicart boards; returns false when
    /// the loaded board has no accessible DIP field.
    pub fn set_dip_switch(&mut self, value: u8) -> bool {
        self.config.dip_switch = Some(value);
        let is_vs = self.is_vs_system();
        let Some(core) = self.machine.as_mut() else {
            return false;
        };
        core.bus.cart.data.dip_switch = value;
        let Cartridge { data, mapper } = &mut core.bus.cart;
        mapper.set_dip_switch(data, value) || is_vs
    }

    /// Applies a host keyboard key event to boards with a keyboard adapter
    /// (`Transformer`). Boards without one ignore it.
    pub fn set_keyboard_key(&mut self, key: u8, pressed: bool) {
        let Some(core) = self.machine.as_mut() else {
            return;
        };
        core.bus.cart.mapper.set_keyboard_key(key, pressed);
    }

    /// Reads a nametable byte (`$2000-$3EFF`) without clocking mappers.
    pub fn peek_nametable(&self, addr: u16) -> u8 {
        let bus = self.bus();
        bus.ppu
            .peek_nametable(&bus.cart, bus.game_genie.as_ref(), addr)
    }

    /// Writes a nametable byte (`$2000-$3EFF`) for white-box probes.
    pub fn poke_nametable(&mut self, addr: u16, value: u8) {
        let Some(core) = self.machine.as_mut() else {
            return;
        };
        let bus = &mut core.bus;
        bus.ppu
            .poke_nametable(&mut bus.cart, bus.game_genie.as_ref(), addr, value);
    }

    /// Serializes the full machine state.
    pub fn save_state(&self) -> EmuResult<Vec<u8>> {
        let mut dst = Vec::with_capacity(16 * 1024);
        self.save_state_into(&mut dst)?;
        Ok(dst)
    }

    /// Serializes the full machine state plus an optional lag-counter section
    /// for frontends that display and restore lag counts across save slots.
    pub fn save_state_with_lag(&self) -> EmuResult<Vec<u8>> {
        let mut dst = Vec::with_capacity(16 * 1024 + LAG_TRAILER_PAYLOAD_LEN);
        self.save_state_with_lag_into(&mut dst)?;
        Ok(dst)
    }

    fn save_state_with_lag_into(&self, dst: &mut Vec<u8>) -> EmuResult<()> {
        self.save_state_inner(dst, StateContents::WithLag)
    }

    /// Serializes the full machine state into `dst`, reusing its allocation.
    ///
    /// Writes the raw core save-state format without the optional frontend
    /// lag-counter section so fixed-size consumers (such as Libretro) keep a
    /// deterministic layout.
    pub fn save_state_into(&self, dst: &mut Vec<u8>) -> EmuResult<()> {
        self.save_state_inner(dst, StateContents::Machine)
    }

    fn save_state_inner(&self, dst: &mut Vec<u8>, contents: StateContents) -> EmuResult<()> {
        let include_lag = contents == StateContents::WithLag;
        if self.nsf.is_some() {
            return Err(EmuError::Unsupported(
                "Save states are not available during NSF playback.".to_string(),
            ));
        }
        let core = self.core();
        let kind = core.bus.cart.data.console_kind;
        let mut w = StateWriter::from_vec(std::mem::take(dst));
        w.write_bytes(STATE_MAGIC);
        w.write_i32(if kind.is_vt() {
            VT_STATE_VERSION
        } else {
            CURRENT_STATE_VERSION
        });
        w.write_bool(core.bus.game_genie.is_some());
        core.save_state(&mut w);
        core.bus.cart.save_state(&mut w);
        if let Some(gg) = core.bus.game_genie.as_ref() {
            gg.save_state(&mut w);
        }
        let input = &core.bus.input;
        let stage3 = input.has_stage3_state(core.bus.cart.data.input_device);
        input.save_peripherals(
            &mut w,
            core.bus.cart.data.mapper_number == 188,
            stage3 || core.vs_peer.is_some(),
        );
        input.save_stage2(&mut w, stage3);
        if stage3 {
            input.save_stage3(&mut w);
        }
        if let Some(epsm) = &core.bus.epsm {
            w.write_bytes(crate::audio::epsm::STATE_TAG);
            epsm.save(&mut w);
            core.bus.apu.save_epsm_mix(&mut w);
        }
        if let Some(device) = &core.bus.cart.data.plug_through {
            device.save(&mut w);
        }
        core.bus.save_um6578(&mut w);
        if let Some(shutter) = &core.bus.ppu.shutter {
            shutter.save(&mut w);
        }
        if let Some(frames) = core.bus.playchoice_frames {
            w.write_bytes(b"PC10");
            w.write_u32(frames);
            w.write_bool(core.bus.coin_held);
        }
        if core.bus.cart.data.vs_hardware_type != 0 {
            w.write_bytes(VS_PROT_STATE_TAG);
            w.write_u8(core.bus.vs_protection_counter);
            w.write_bool(core.bus.vs_xev_select);
        }
        if core.bus.cart.data.mapper_number == 20 {
            w.write_bytes(FDS_AUTO_STATE_TAG);
            core.bus.cart.mapper.save_fds_auto_state(&mut w);
        }
        core.bus.ppu.save_overclock_latch(&mut w);
        if !kind.is_vt() {
            core.bus.ppu.save_bus_decay(&mut w);
            core.save_vs_peer(&mut w, contents != StateContents::Machine);
            if self.is_vs_system() || core.bus.cart.data.mapper_number == 124 {
                w.write_bytes(b"VSIN");
                w.write_u8(self.vs_coin_frames as u8);
                w.write_u8(self.vs_coin2_frames as u8);
                w.write_u8(self.vs_service_frames as u8);
                // Coin edges use the raw panel buttons, before VS wiring
                // exchanges Start/Select or forces a protection line.
                w.write_bytes(b"VBTN");
                w.write_bytes(&[self.buttons1, self.buttons2]);
            }
            if include_lag {
                let (count, lagged, polled) = core.bus.input.lag_state();
                if count != 0 || lagged || polled {
                    w.write_bytes(LAG_TRAILER_TAG);
                    w.write_i64(count as i64);
                    w.write_u8(u8::from(lagged) | (u8::from(polled) << 1));
                }
            }
        }
        if kind.is_vt() {
            let caps = crate::vt::VtCapabilities::for_console(kind);
            let marker = if caps.vt369_palette {
                VT_M4_MAGIC
            } else if caps.vt32_palette {
                VT_M3_MAGIC
            } else if caps.vt03_palette {
                VT_M2_MAGIC
            } else {
                VT_M1_MAGIC
            };
            w.write_bytes(marker);
            core.save_vt_state(&mut w);
            core.bus.ppu.save_extended_state(&mut w);
            if caps.vt369_palette {
                core.bus.save_vt369_state(&mut w);
            }
            if let Some(encryption) = core
                .bus
                .vt_regs
                .as_deref()
                .and_then(|regs| regs.vt32_encryption.as_ref())
            {
                encryption.save(&mut w);
                core.bus.apu.save_vt32_state(&mut w);
                w.write_bool(core.bus.ppu.vt32_remove_blueish_cast());
            }
            if include_lag {
                let (count, lagged, polled) = core.bus.input.lag_state();
                if count != 0 || lagged || polled {
                    w.write_bytes(LAG_TRAILER_TAG);
                    w.write_i64(count as i64);
                    w.write_u8(u8::from(lagged) | (u8::from(polled) << 1));
                }
            }
            VtState::write(
                &mut w,
                kind,
                &core.bus.ram[0x800..],
                core.bus.vt_regs.as_deref(),
            );
        }
        *dst = w.into_bytes();
        Ok(())
    }

    /// Restores a state previously produced by [`Emulator::save_state`] or
    /// [`Emulator::save_state_with_lag`]. A rejected state leaves the live machine intact.
    pub fn load_state(&mut self, data: &[u8]) -> EmuResult<()> {
        self.load_transaction(|emu| emu.load_state_unchecked(data))
    }

    // Internal snapshots and the outer replay transaction already own a rollback point.
    fn load_state_unchecked(&mut self, data: &[u8]) -> EmuResult<()> {
        let mut r = StateReader::new(data);
        let magic = r.read_bytes(STATE_MAGIC.len())?;
        if magic != STATE_MAGIC {
            return Err(EmuError::corrupt_state("Not a YukiNES save state."));
        }
        let version = r.read_i32()?;
        if !(MIN_STATE_VERSION..=VT_STATE_VERSION).contains(&version) {
            return Err(EmuError::UnsupportedSaveState(version));
        }
        let bus = self.bus();
        let kind = bus.cart.data.console_kind;
        let is_vt_state = version == VT_STATE_VERSION;
        match (kind.is_vt(), is_vt_state) {
            (false, true) => {
                return Err(EmuError::corrupt_state(
                    "A v14 VT save state requires a VT console.",
                ));
            }
            (true, false) => {
                return Err(EmuError::corrupt_state(format!(
                    "The loaded {kind:?} console requires a v14 VT save state (found v{version})."
                )));
            }
            _ => {}
        }
        let has_game_genie = bus.game_genie.is_some();
        if version < 13 && has_game_genie {
            return Err(EmuError::corrupt_state(
                "This state predates Game Genie support; disable the BIOS before loading it.",
            ));
        }
        if version >= 13 && r.read_bool()? != has_game_genie {
            return Err(EmuError::corrupt_state(
                "Game Genie BIOS setting must match the save state.",
            ));
        }
        let vt_state = if is_vt_state {
            let (legacy, vt_state) = VtState::split_from(r.read_bytes(r.remaining())?, kind)?;
            r = StateReader::new(legacy);
            Some(vt_state)
        } else {
            None
        };
        let core = self.core_mut();
        let legacy_version = version.min(CURRENT_STATE_VERSION);
        core.load_state(&mut r, legacy_version)?;
        // On PAL hardware the PPU advances 16 dots every 5 CPU cycles.
        // The legacy CPU state stores the cycle count but omits the fraction.
        if core.bus.machine == Machine::Pal {
            core.cpu.set_dot_accum(core.cpu.cycle.rem_euclid(5) as i32);
        }
        core.bus.cart.load_state(&mut r, legacy_version)?;
        if let Some(gg) = core.bus.game_genie.as_mut() {
            gg.load_state(&mut r)?;
        }
        if version >= CURRENT_STATE_VERSION {
            core.bus.input.load_peripherals(&mut r)?;
        }
        core.bus.input.load_stage2(&mut r, core.bus.cart.data.input_device)?;
        core.bus.input.load_stage3(&mut r)?;
        if let Some(epsm) = &mut core.bus.epsm {
            if r.consume_prefix(crate::audio::epsm::STATE_TAG) {
                epsm.load(&mut r, core.bus.machine)?;
                core.bus.apu.load_epsm_mix(&mut r)?;
            } else {
                epsm.reset();
                core.bus.apu.clear_epsm_mix();
            }
        }
        if r.consume_prefix(b"PLUG") != core.bus.cart.data.plug_through.is_some() {
            return Err(EmuError::corrupt_state(
                "Plug-through setting must match the save state.",
            ));
        }
        if let Some(device) = &mut core.bus.cart.data.plug_through {
            device.load_state(&mut r)?;
        }
        core.bus.load_um6578(&mut r)?;
        if let Some(shutter) = &mut core.bus.ppu.shutter {
            shutter.load(&mut r)?;
        }
        if let Some(frames) = &mut core.bus.playchoice_frames {
            if r.consume_prefix(b"PC10") {
                *frames = r.read_u32()?;
                core.bus.coin_held = r.read_bool()?;
            } else {
                *frames = 0;
                core.bus.coin_held = false;
            }
        }
        if r.consume_prefix(VS_PROT_STATE_TAG) {
            core.bus.vs_protection_counter = r.read_u8()?;
            core.bus.vs_xev_select = r.read_bool()?;
        } else {
            core.bus.vs_protection_counter = 0;
            core.bus.vs_xev_select = false;
        }
        if r.consume_prefix(FDS_AUTO_STATE_TAG) {
            core.bus.cart.mapper.load_fds_auto_state(&mut r)?;
        } else {
            core.bus.cart.mapper.fds_reset_auto_insert_runtime();
        }
        core.bus.ppu.load_overclock_latch(&mut r)?;
        let mut lag_state = (0u64, false, false);
        if let Some(mut vt_state) = vt_state {
            core.bus.ram[0x800..].copy_from_slice(vt_state.high_ram);
            if let (Some(old), Some(new)) = (&mut core.bus.vt_regs, &mut vt_state.regs) {
                new.vt369 = old.vt369.take();
            }
            core.bus.vt_regs = vt_state.regs;
            let caps = crate::vt::VtCapabilities::for_console(kind);
            if r.is_empty() {
                core.reset_vt_runtime();
                core.bus.ppu.load_extended_state(&mut r, false)?;
            } else {
                let marker = r.read_bytes(VT_M1_MAGIC.len())?;
                let m2 = marker == VT_M2_MAGIC;
                let m3 = marker == VT_M3_MAGIC;
                let m4 = marker == VT_M4_MAGIC;
                if !(marker == VT_M1_MAGIC
                    || m2 && caps.vt03_palette
                    || m3 && caps.vt32_palette
                    || m4 && caps.vt369_palette)
                {
                    return Err(EmuError::corrupt_state("Unknown v14 VT hardware state."));
                }
                core.load_vt_state(&mut r, m2 || !caps.vt03_palette)?;
                core.bus.ppu.load_extended_state(&mut r, m2 || m3 || m4)?;
                if m4 {
                    core.bus.load_vt369_state(&mut r)?;
                }
                if caps.vt32_palette {
                    core.bus.reset_vt32_encryption();
                    if m3 {
                        core.bus
                            .vt_regs
                            .as_deref_mut()
                            .and_then(|regs| regs.vt32_encryption.as_mut())
                            .unwrap()
                            .load(&mut r)?;
                        core.bus.apu.load_vt32_state(&mut r)?;
                        core.bus.ppu.set_vt32_remove_blueish_cast(r.read_bool()?);
                    } else {
                        core.bus.apu.enable_vt32();
                    }
                }
                if r.consume_prefix(LAG_TRAILER_TAG) {
                    let count = r.read_i64()? as u64;
                    let flags = r.read_u8()?;
                    if flags & !0x03 != 0 {
                        return Err(EmuError::corrupt_state("Invalid lag counter flags."));
                    }
                    lag_state = (count, flags & 1 != 0, flags & 2 != 0);
                }
                if !r.is_empty() {
                    return Err(EmuError::corrupt_state(
                        "Unexpected bytes in v14 VT hardware state.",
                    ));
                }
            }
            if let Some(regs) = core.bus.vt_regs.as_deref_mut() {
                core.bus.cart.mapper.sync_vt(&mut core.bus.cart.data, regs);
            }
            core.bus.oam_dma_active = core.cpu.oam_dma_active();
        } else {
            core.bus.ppu.load_bus_decay(&mut r)?;
            core.load_vs_peer(&mut r, legacy_version)?;
        }
        let mut pulses = [0; 3];
        let mut cabinet_buttons = None;
        if !kind.is_vt() {
            if r.consume_prefix(b"VSIN") {
                pulses = [r.read_u8()?, r.read_u8()?, r.read_u8()?].map(|n| i32::from(n.min(4)));
                if r.consume_prefix(b"VBTN") {
                    cabinet_buttons = Some([r.read_u8()?, r.read_u8()?]);
                }
            }
            if r.consume_prefix(LAG_TRAILER_TAG) {
                let count = r.read_i64()? as u64;
                let flags = r.read_u8()?;
                if flags & !0x03 != 0 {
                    return Err(EmuError::corrupt_state("Invalid lag counter flags."));
                }
                lag_state = (count, flags & 1 != 0, flags & 2 != 0);
            } else if (1..LAG_TRAILER_TAG.len()).contains(&r.remaining())
                && LAG_TRAILER_TAG.starts_with(r.read_bytes(r.remaining())?)
            {
                return Err(EmuError::corrupt_state("Truncated lag counter tag."));
            }
        }
        let sound_mode = core.bus.vt369_sound_mode();
        let corrected = core.bus.ppu.vt32_remove_blueish_cast();
        if let Some(mode) = sound_mode {
            self.config.vt369_sound_mode = mode;
        }
        if kind == crate::rom::ConsoleKind::Vt32 {
            self.config.vt32_remove_blueish_cast = corrected;
        }
        if let Some(buttons) = cabinet_buttons {
            [self.buttons1, self.buttons2] = buttons;
        }
        [self.vs_coin_frames, self.vs_coin2_frames, self.vs_service_frames] = pulses;
        {
            let bus = &mut self.core_mut().bus;
            bus.input.vs_coin = pulses[0] != 0;
            bus.input.vs_coin2 = pulses[1] != 0;
            bus.input.vs_service = pulses[2] != 0;
            bus.input.set_lag_state(lag_state);
        }
        self.composite_active = false;
        Ok(())
    }

    /// Runs until the PPU completes a frame.
    pub fn step_frame(&mut self) {
        self.step_frame_with_video(true);
    }

    /// Runs until the PPU completes a frame, optionally skipping composite
    /// signal decoding when video presentation is disabled by the frontend.
    pub fn step_frame_with_video(&mut self, render_composite: bool) {
        if self.bus().playchoice_frames == Some(0) {
            return;
        }
        if self.nsf.is_some() {
            let mut nsf = self.nsf.take().expect("nsf");
            nsf.step_frame(self.core_mut());
            self.nsf = Some(nsf);
        } else {
            let core = self.core_mut();
            core.bus.ppu.sync_adjusted_palette();
            if let Some(peer) = core.vs_peer.as_deref_mut() {
                peer.bus.ppu.sync_adjusted_palette();
            }
            core.step_frame();
            if let Some(frames) = &mut core.bus.playchoice_frames {
                *frames -= 1;
            }
            let frame_count = core.bus.ppu.frame_count as u64;
            core.bus.cart.mapper.fds_end_frame(frame_count);
        }
        if self.vs_coin_frames > 0 {
            self.vs_coin_frames -= 1;
            self.core_mut().bus.input.vs_coin = self.vs_coin_frames > 0;
        }
        if self.vs_coin2_frames > 0 {
            self.vs_coin2_frames -= 1;
            self.core_mut().bus.input.vs_coin2 = self.vs_coin2_frames > 0;
        }
        if self.vs_service_frames > 0 {
            self.vs_service_frames -= 1;
            self.core_mut().bus.input.vs_service = self.vs_service_frames > 0;
        }
        if render_composite {
            self.refresh_composite_frame();
        }
    }

    /// Runs `frames` speculative frames ahead using the current input state,
    /// copies the resulting display frame into `out_pixels`, and rolls the
    /// machine back to the exact state captured before speculation.
    ///
    /// Callers should drain audio and update rewind for the real frame before
    /// invoking this method. Returns `Ok(Some((width, height)))` when a
    /// speculative frame was produced, or `Ok(None)` when run-ahead was skipped
    /// (e.g. `frames == 0`, NSF playback, tape activity, or active FDS write).
    pub fn speculate_run_ahead(
        &mut self,
        frames: u8,
        state_scratch: &mut Vec<u8>,
        out_pixels: &mut Vec<u32>,
    ) -> EmuResult<Option<(u32, u32)>> {
        if frames == 0
            || self.machine.is_none()
            || self.nsf.is_some()
            || self.is_fds()
            || self.tape_status() != TapeStatus::Stopped
            || self.core().bus.ppu.vt369_video().is_some()
        {
            return Ok(None);
        }
        let saved_vs_coin = self.vs_coin_frames;
        let saved_vs_coin2 = self.vs_coin2_frames;
        let saved_vs_service = self.vs_service_frames;
        let (
            saved_input_vs,
            saved_vs_prot,
            saved_vs_xev,
            saved_dot_accum,
            saved_open_bus_stamp,
            saved_composite_phases,
            saved_fs_indices,
            saved_lag_state,
            saved_expansion_transient,
            saved_apu_filters,
        ) = {
            let core = self.machine.as_ref().expect("no media loaded");
            let input = &core.bus.input;
            self.run_ahead_fb.clear();
            self.run_ahead_fb.extend_from_slice(&core.bus.ppu.framebuffer[..]);
            self.run_ahead_raw.clear();
            self.run_ahead_raw.extend_from_slice(&core.bus.ppu.raw_pixels[..]);
            (
                (input.vs_coin, input.vs_coin2, input.vs_service),
                core.bus.vs_protection_counter,
                core.bus.vs_xev_select,
                core.cpu.dot_accum(),
                core.bus.ppu.open_bus_stamp(),
                (
                    core.bus.ppu.composite_phase,
                    core.bus.ppu.prev_composite_phase,
                    core.bus.ppu.has_raw_frame,
                    core.bus.ppu.raw_frame_building,
                ),
                input.four_score_indices(),
                input.lag_state(),
                input.snapshot_expansion_transient(),
                core.bus.apu.snapshot_filter_state(),
            )
        };

        let saved_peer = self.vs_peer().map(|peer| {
            (
                peer.bus.ppu.raw_pixels.clone(),
                peer.bus.ppu.has_raw_frame,
                peer.bus.ppu.raw_frame_building,
                peer.bus.apu.snapshot_filter_state(),
            )
        });
        self.save_state_inner(state_scratch, StateContents::Checkpoint)?;
        let count = frames.min(4);
        // The decoder uses the last raw raster and the two PPU phases.
        // Speculative frames still run every dot and produce normal PCM.
        let composite = self.can_use_composite();
        for i in 1..=count {
            self.step_frame_with_video(!composite || i == count);
            self.core_mut().bus.apu.discard_buffered_samples();
        }
        let view = self.frame_view();
        let dims = (view.width, view.height);
        out_pixels.clear();
        out_pixels.extend_from_slice(view.pixels);

        let restore = self.load_state_unchecked(state_scratch);
        self.vs_coin_frames = saved_vs_coin;
        self.vs_coin2_frames = saved_vs_coin2;
        self.vs_service_frames = saved_vs_service;
        {
            let core = self.machine.as_mut().expect("no media loaded");
            core.cpu.set_dot_accum(saved_dot_accum);
            core.bus.ppu.set_open_bus_stamp(saved_open_bus_stamp);
            (
                core.bus.ppu.composite_phase,
                core.bus.ppu.prev_composite_phase,
                core.bus.ppu.has_raw_frame,
                core.bus.ppu.raw_frame_building,
            ) = saved_composite_phases;
            if self.run_ahead_fb.len() == core.bus.ppu.framebuffer.len() {
                core.bus.ppu.framebuffer.copy_from_slice(&self.run_ahead_fb);
            }
            if self.run_ahead_raw.len() == core.bus.ppu.raw_pixels.len() {
                core.bus.ppu.raw_pixels.copy_from_slice(&self.run_ahead_raw);
            }
            core.bus.input.vs_coin = saved_input_vs.0;
            core.bus.input.vs_coin2 = saved_input_vs.1;
            core.bus.input.vs_service = saved_input_vs.2;
            core.bus.input.set_four_score_indices(saved_fs_indices);
            core.bus.input.set_lag_state(saved_lag_state);
            core.bus
                .input
                .restore_expansion_transient(saved_expansion_transient);
            core.bus.vs_protection_counter = saved_vs_prot;
            core.bus.vs_xev_select = saved_vs_xev;
            if let (Some(peer), Some((raw, has_raw, building, filters))) =
                (&mut core.vs_peer, saved_peer)
            {
                peer.bus.ppu.raw_pixels = raw;
                peer.bus.ppu.has_raw_frame = has_raw;
                peer.bus.ppu.raw_frame_building = building;
                peer.bus.apu.restore_filter_state(filters);
                core.refresh_vs_frame();
            }
            core.bus.apu.restore_filter_state(saved_apu_filters);
            core.bus.apu.discard_buffered_samples();
        }
        self.refresh_composite_frame();
        restore?;
        Ok(Some(dims))
    }

    /// Executes one CPU instruction.
    pub fn step_cpu(&mut self) {
        let core = self.core_mut();
        if core.bus.playchoice_frames == Some(0) {
            return;
        }
        let before = core.bus.ppu.frame_count;
        core.step_cpu();
        if core.bus.ppu.frame_count != before {
            if let Some(frames) = &mut core.bus.playchoice_frames {
                *frames -= 1;
            }
        }
    }

    /// Number of rewind snapshots currently buffered.
    pub fn rewind_count(&self) -> usize {
        self.rewind.len()
    }

    /// Approximate heap bytes currently held by the rewind buffer.
    pub fn rewind_bytes(&self) -> usize {
        self.rewind.memory_bytes()
    }

    /// Call once per completed frame; captures a snapshot when due.
    pub fn update_rewind(&mut self) {
        if self.tape_status() != TapeStatus::Stopped {
            return;
        }
        if self.nsf.is_some() || self.machine.is_none() {
            return;
        }
        let capacity = self.config.rewind_capacity;
        if capacity == 0 {
            self.rewind.clear();
            return;
        }
        let interval = self.config.rewind_interval.max(1) as i64;
        if self.frame_count() % interval != 0 {
            return;
        }
        let frame = self.frame_count();
        let mut scratch = self.rewind.take_scratch();
        if self.save_state_with_lag_into(&mut scratch).is_ok() {
            self.rewind.push(frame, scratch, capacity);
        } else {
            self.rewind.recycle_scratch(scratch);
        }
    }

    /// Steps one rewind tick back. Returns false when the buffer is empty.
    pub fn rewind_step(&mut self) -> bool {
        let now = self.frame_count();
        let Some(snapshot) = self.rewind.pop_before(now) else {
            return false;
        };
        let ok = self.load_state(&snapshot).is_ok();
        self.rewind.recycle_scratch(snapshot);
        ok
    }

    /// Clears the rewind buffer.
    pub fn clear_rewind(&mut self) {
        self.rewind.clear();
    }

    /// Player 1 button state (bit 0 = A ... bit 7 = Right).
    pub fn set_buttons1(&mut self, buttons: u8) {
        let coin_was_pressed = ((self.buttons1 | self.buttons2) & 0x04) != 0;
        self.buttons1 = buttons;
        self.start_vs_coin_pulse(coin_was_pressed);
        self.apply_controller_buttons();
        if let Some(hyper) = self.core_mut().bus.input.bandai_hyper_shot.as_mut() {
            hyper.set_buttons(buttons);
        }
        self.sync_mat_buttons();
    }

    /// Player 2 button state.
    pub fn set_buttons2(&mut self, buttons: u8) {
        let coin_was_pressed = ((self.buttons1 | self.buttons2) & 0x04) != 0;
        self.buttons2 = buttons;
        if self.bus().playchoice_frames.is_some() {
            // P2 Select doubles as an edge-triggered cabinet coin switch.
            let pressed = buttons & 4 != 0;
            if pressed && !self.bus().coin_held {
                self.insert_vs_coin(0);
            }
            self.bus_mut().coin_held = pressed;
        } else {
            self.start_vs_coin_pulse(coin_was_pressed);
        }
        self.apply_controller_buttons();
        self.sync_mat_buttons();
    }

    /// The second cabinet has a separate coin line shared by its two
    /// players. A protection CPU on a single-screen cabinet has no slot.
    pub fn set_extra_buttons(&mut self, p3: u8, p4: u8) {
        let dual = self.vs_peer().is_some() && self.cart().data.vs_hardware_type == 5;
        let input = &mut self.bus_mut().input;
        let prior = input.controller3.live_state() | input.controller4.live_state();
        input.controller3.set_buttons(p3);
        input.controller4.set_buttons(p4);
        if dual && prior & 4 == 0 && (p3 | p4) & 4 != 0 {
            self.insert_vs_coin(1);
        }
    }

    fn sync_mat_buttons(&mut self) {
        let buttons = self.buttons1 as u16 | ((self.buttons2 as u16) << 8);
        self.core_mut().bus.input.set_mat_buttons(buttons);
    }

    fn apply_controller_buttons(&mut self) {
        let mut p1 = self.buttons1;
        let mut p2 = self.buttons2;
        let cart = self.cart();
        let vs = cart.data.console_type == 1 || matches!(cart.data.input_device, 4..=6);
        let has_coin_input = self.is_vs_system() || cart.data.mapper_number == 124;
        let coin_pulse = self.vs_coin_frames > 0;
        let bus = self.bus_mut();
        bus.input.vs_coin = has_coin_input && coin_pulse;
        if vs {
            (p1, p2) = crate::vs_dual::cabinet_buttons(&bus.cart.data, p1, p2);
        }
        if bus.playchoice_frames.is_some() {
            p2 &= !4;
        }
        bus.input.controller1.set_buttons(p1);
        bus.input.controller2.set_buttons(p2);
    }

    fn start_vs_coin_pulse(&mut self, was_pressed: bool) {
        let cart = self.cart();
        let vs = cart.data.console_type == 1
            || matches!(cart.data.input_device, 4..=7)
            || cart.data.mapper_number == 124;
        let is_pressed = ((self.buttons1 | self.buttons2) & 0x04) != 0;
        if vs && !was_pressed && is_pressed {
            self.vs_coin_frames = 4;
        }
    }

    /// Blargg test-ROM result protocol (`$6000`, i.e. WRAM[0]).
    pub fn test_result(&self) -> u8 {
        self.cart().data.wram[0]
    }

    /// Blargg test-ROM message (`$6001..` signature `DE B0 61` + text).
    pub fn test_message(&self) -> String {
        let sig = &self.cart().data.wram;
        if !(sig[1] == 0xDE && sig[2] == 0xB0 && sig[3] == 0x61) {
            return String::new();
        }
        let mut out = String::new();
        let mut i = 4;
        while i < sig.len() && sig[i] != 0 {
            out.push(sig[i] as char);
            i += 1;
        }
        out
    }
}

fn has_extension(path: &str, expected: &str) -> bool {
    std::path::Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case(expected))
}

fn is_nsf_bytes(data: &[u8]) -> bool {
    data.starts_with(b"NESM\x1a") || data.starts_with(b"NSFE")
}

fn is_fds_bytes(data: &[u8], path: &str) -> bool {
    crate::rom::fds::is_fds(data)
        || (has_extension(path, "fds")
            && !data.is_empty()
            && data.len() % crate::rom::fds::SIDE_SIZE == 0)
        || (has_extension(path, "qd")
            && !data.is_empty()
            && data.len() % crate::rom::fds::QD_SIDE_SIZE == 0)
}
