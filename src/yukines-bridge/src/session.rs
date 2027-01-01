use crate::config::{BatteryMode, BootConfig, LiveConfig};
use crate::input::FrameInput;
use crate::media::{CartInfo, FdsStatus, MediaKind, NsfInfo};
use yukines_core::error::{EmuError, EmuResult};
use yukines_core::input::{ControllerMode, ExpansionDevice, TapeFormat, TapeImage, TapeStatus};
use yukines_core::ppu::{Mirroring, Palette};
use yukines_core::rom::Cheat;
use yukines_core::{Emulator, FrameView, Machine};

/// Pure Rust host facade. One session owns one independent emulator instance.
pub struct HostSession {
    emu: Emulator,
    boot_cfg: BootConfig,
    live_cfg: LiveConfig,
    palette: Palette,
    battery_mode: BatteryMode,
    stereo_scratch: Vec<i16>,
    run_ahead_state: Vec<u8>,
    run_ahead_pixels: Vec<u32>,
    run_ahead_size: (u32, u32),
    run_ahead_valid: bool,
}

impl Default for HostSession {
    fn default() -> Self {
        Self::new()
    }
}

impl HostSession {
    pub fn new() -> Self {
        Self {
            emu: Emulator::new(),
            boot_cfg: BootConfig::default(),
            live_cfg: LiveConfig::default(),
            palette: Palette::default(),
            battery_mode: BatteryMode::DiskBesideRom,
            stereo_scratch: Vec::new(),
            run_ahead_state: Vec::new(),
            run_ahead_pixels: Vec::new(),
            run_ahead_size: (0, 0),
            run_ahead_valid: false,
        }
    }

    pub fn is_loaded(&self) -> bool {
        self.emu.is_loaded()
    }

    pub fn boot_config(&self) -> &BootConfig {
        &self.boot_cfg
    }

    pub fn live_config(&self) -> &LiveConfig {
        &self.live_cfg
    }

    pub fn battery_mode(&self) -> BatteryMode {
        self.battery_mode
    }

    pub fn set_battery_mode(&mut self, mode: BatteryMode) {
        self.battery_mode = mode;
        let host_managed = mode == BatteryMode::HostManaged;
        self.emu.config.auto_save_battery = !host_managed;
        self.emu.config.load_battery_from_disk = !host_managed;
    }

    pub fn set_boot_config(&mut self, config: BootConfig) {
        self.boot_cfg = config;
        self.apply_boot_config();
    }

    fn apply_boot_config(&mut self) {
        let cfg = &self.boot_cfg;
        self.emu.config.region_mode = cfg.region_mode;
        self.emu.config.initial_ram_mode = cfg.initial_ram_mode;
        self.emu.config.power_up_alignment = cfg.power_up_alignment;
        self.emu.config.auto_patch = cfg.auto_patch;
        self.emu.config.enable_game_genie = cfg.enable_game_genie;
        self.emu.config.fds_bios_path = cfg.bios.resolved_fds_path();
        self.emu.config.study_box_bios_path = cfg.bios.resolved_study_box_path();
        self.emu.config.game_genie_bios_path = cfg.bios.resolved_game_genie_path();
        self.emu.config.epsm_adpcm_rom_path = cfg.bios.resolved_epsm_adpcm_path();
        self.emu.config.port1_device = cfg.port1_device.as_core_name().to_string();
        self.emu.config.port2_device = cfg.port2_device.as_core_name().to_string();
        self.emu.config.expansion_device = cfg.expansion_device;
        self.emu.config.rewind_interval = cfg.rewind_interval;
        self.emu.config.rewind_capacity = cfg.rewind_capacity;
        self.emu.config.dip_switch = cfg.dip_switch;
        self.emu.config.fds_auto_insert_disk = self.live_cfg.fds_auto_insert_disk;
        self.emu.config.composite_mode = self.live_cfg.composite_mode;
        self.emu.config.composite_merge_fields = self.live_cfg.composite_merge_fields;
        self.emu.config.color_settings = self.live_cfg.color_settings.clamped();
        self.emu.config.vt03_palette_style = self.live_cfg.vt03_palette_style;
        self.emu.config.vt32_remove_blueish_cast = self.live_cfg.vt32_remove_blueish_cast;
        self.emu.config.vt369_sound_mode = self.live_cfg.vt369_sound_mode;
        self.set_battery_mode(self.battery_mode);
    }

    pub fn set_live_config(&mut self, config: LiveConfig) -> EmuResult<()> {
        self.set_live_config_with_video(config, true)
    }

    pub fn set_live_config_with_video(
        &mut self,
        config: LiveConfig,
        render_video: bool,
    ) -> EmuResult<()> {
        if config.sample_rate <= 0 {
            return Err(EmuError::Unsupported(
                "Audio sample rate must be positive.".to_string(),
            ));
        }
        if self.live_cfg.vt369_bios_path != config.vt369_bios_path {
            let path = config.vt369_bios_path.trim();
            let bios = if path.is_empty() {
                None
            } else {
                Some(crate::tools::read_vt369_bios(std::path::Path::new(path))?)
            };
            self.emu
                .set_vt369_bios(bios.as_ref().map(|bytes| bytes.as_slice()))?;
        }
        self.live_cfg = config;
        self.apply_vt_config();
        self.apply_live_state_with_video(render_video);
        Ok(())
    }

    /// Supplies host-owned firmware bytes and clears the configured file path.
    pub fn set_vt369_bios(&mut self, bios: Option<&[u8]>) -> EmuResult<()> {
        self.emu.set_vt369_bios(bios)?;
        self.live_cfg.vt369_bios_path.clear();
        Ok(())
    }

    fn apply_vt_config(&mut self) {
        let cfg = &self.live_cfg;
        self.emu.set_vt03_palette_style(cfg.vt03_palette_style);
        self.emu
            .set_vt32_remove_blueish_cast(cfg.vt32_remove_blueish_cast);
        self.emu.set_vt369_sound_mode(cfg.vt369_sound_mode);
    }

    pub fn apply_live_state(&mut self) {
        self.apply_live_state_with_video(true);
    }

    fn apply_live_state_with_video(&mut self, render_video: bool) {
        if !self.emu.is_loaded() {
            return;
        }
        let cfg = &self.live_cfg;
        let mut volumes = cfg.channel_volumes;
        if let Some(player) = &mut self.emu.nsf {
            player.playback = cfg.nsf_playback;
            player.header.metadata.apply_mix(&mut volumes);
        }
        let is_nsf = self.emu.is_nsf();
        let bus = self.emu.bus_mut();
        bus.apu.set_sample_rate(cfg.sample_rate);
        bus.apu.stereo = cfg.stereo;
        bus.apu.stereo_delay_ms = cfg.stereo_delay_ms;
        bus.apu.swap_duty_cycles = cfg.swap_duty_cycles;
        bus.apu.reverse_dmc_bits = cfg.reverse_dmc_bits;
        bus.apu.reduce_dmc_popping = cfg.reduce_dmc_popping;
        bus.apu.silence_triangle_high_freq = cfg.silence_triangle_high_freq;
        bus.cart.data.multiplex_n163 = !cfg.clean_n163;
        bus.apu.expansion_gain = f64::from(cfg.expansion_percent.min(200)) / 100.0;
        bus.apu.enable_pulse1 = cfg.enable_pulse1;
        bus.apu.enable_pulse2 = cfg.enable_pulse2;
        bus.apu.enable_triangle = cfg.enable_triangle;
        bus.apu.enable_noise = cfg.enable_noise;
        bus.apu.enable_dmc = cfg.enable_dmc;
        bus.apu.enable_expansion = cfg.enable_expansion;
        bus.apu.epsm_volume = cfg.epsm_volume;
        bus.apu.channel_volumes[..volumes.len()].copy_from_slice(&volumes);
        bus.apu.channel_enabled[..cfg.channel_enabled.len()].copy_from_slice(&cfg.channel_enabled);
        bus.apu.channel_pans[..cfg.channel_pans.len()].copy_from_slice(&cfg.channel_pans);
        bus.input.controller_mode = cfg.controller_mode;
        bus.ppu.hide_background = cfg.hide_background;
        bus.ppu.hide_sprites = cfg.hide_sprites;
        bus.ppu.unlimited_sprites = cfg.unlimited_sprites;
        bus.ppu.adaptive_sprite_limit = cfg.adaptive_sprite_limit;
        let (before_nmi, after_nmi) = if is_nsf {
            (0, 0)
        } else {
            (
                cfg.overclock_before_nmi.clamp(0, 1000),
                cfg.overclock_extra_lines.clamp(0, 1000),
            )
        };
        bus.ppu.overclock_before_nmi = before_nmi;
        bus.ppu.overclock_extra_lines = after_nmi;
        bus.cart
            .mapper
            .set_fds_write_protected(cfg.fds_write_protected);
        let auto_insert = cfg.fds_auto_insert_disk;
        let composite_mode = cfg.composite_mode;
        let composite_merge = cfg.composite_merge_fields;
        let color_settings = cfg.color_settings.clamped();
        let palette = self.palette;
        self.emu.set_fds_auto_insert(auto_insert);
        self.emu.set_palette_with_render(palette, render_video);
        self.emu
            .set_color_settings_with_render(color_settings, render_video);
        self.emu
            .set_composite_video_with_render(composite_mode, composite_merge, render_video);
        // Any live display/config change invalidates a cached speculative frame so
        // paused viewers immediately see the updated video output.
        self.run_ahead_valid = false;
    }

    pub fn reconnect_devices(&mut self) {
        self.reconnect_devices_with_video(true);
    }

    pub fn reconnect_devices_with_video(&mut self, render_video: bool) {
        self.apply_boot_config();
        self.emu.reconnect_devices();
        self.apply_live_state_with_video(render_video);
    }

    /// Configured controller mode with the loaded cartridge's adapter applied.
    pub fn controller_mode(&self) -> ControllerMode {
        if self.emu.is_loaded() {
            self.emu.bus().input.effective_controller_mode()
        } else {
            self.live_cfg.controller_mode
        }
    }

    pub fn has_dual_pointers(&self) -> bool {
        self.emu.is_loaded() && self.emu.bus().input.has_dual_pointers()
    }

    pub fn has_keyboard(&self) -> bool {
        self.keyboard_device().is_some()
    }

    pub fn keyboard_device(&self) -> Option<ExpansionDevice> {
        self.emu.machine.as_ref()?.bus.input.keyboard_device()
    }

    pub fn expansion_device(&self) -> Option<ExpansionDevice> {
        self.emu.machine.as_ref()?.bus.input.expansion_device()
    }

    pub fn expansion_matches_config(&self) -> bool {
        let Some(core) = self.emu.machine.as_ref() else {
            return true;
        };
        core.bus.input.matches_expansion_config(
            core.bus.cart.data.input_device,
            self.boot_cfg.expansion_device,
        )
    }

    pub fn ports_match_config(&self) -> bool {
        let Some(core) = self.emu.machine.as_ref() else {
            return true;
        };
        let input = &core.bus.input;
        let device = core.bus.cart.data.input_device;
        let actual_snes = input.snes_ports();
        let configured = [
            self.boot_cfg.port1_device.as_core_name(),
            self.boot_cfg.port2_device.as_core_name(),
        ];
        for (i, &name) in configured.iter().enumerate() {
            let want_snes = name == "SnesController"
                || name == "VirtualBoyController"
                || (name == "StandardPad" && device == 0x2b);
            if actual_snes[i] != want_snes {
                return false;
            }
        }
        true
    }

    pub fn snes_ports(&self) -> [bool; 2] {
        self.emu.machine.as_ref().map_or([false; 2], |core| core.bus.input.snes_ports())
    }

    pub fn has_light_gun(&self) -> bool {
        self.emu.machine.as_ref().is_some_and(|core| core.bus.input.has_light_gun())
    }

    pub fn mouse_ports(&self) -> [Option<crate::MouseKind>; 2] {
        self.emu.machine.as_ref().map_or([None; 2], |core| core.bus.input.mouse_ports())
    }

    pub fn has_mouse(&self) -> bool {
        self.emu.machine.as_ref().is_some_and(|core| core.bus.input.has_mouse())
    }

    pub fn has_tape(&self) -> bool {
        self.emu.has_tape()
    }

    pub fn tape_status(&self) -> TapeStatus {
        self.emu.tape_status()
    }

    pub fn play_tape(&mut self, format: TapeFormat, bytes: &[u8]) -> EmuResult<()> {
        self.emu.play_tape(TapeImage::decode(format, bytes)?)
    }

    pub fn record_tape(&mut self) -> EmuResult<()> {
        self.emu.record_tape()
    }

    pub fn recorded_tape(&self, format: TapeFormat) -> Option<Vec<u8>> {
        self.emu.recording_tape().map(|image| image.encode(format))
    }

    pub fn stop_tape(&mut self) {
        self.emu.stop_tape();
    }

    pub fn has_barcode_reader(&self) -> bool {
        self.emu.has_barcode_reader()
    }

    pub fn set_barcode(&mut self, code: &str) -> bool {
        self.emu.set_barcode(code)
    }

    pub fn load_file(&mut self, path: &str) -> EmuResult<()> {
        self.run_ahead_valid = false;
        self.apply_boot_config();
        self.emu.load_rom(path)?;
        self.apply_live_state();
        Ok(())
    }

    pub fn load_bytes(&mut self, data: &[u8], virtual_path: &str) -> EmuResult<()> {
        self.load_bytes_with_save_path(data, virtual_path, None)
    }

    /// Override battery storage for this image without changing its media path.
    pub fn load_bytes_with_save_path(
        &mut self,
        data: &[u8],
        virtual_path: &str,
        save_path: Option<std::path::PathBuf>,
    ) -> EmuResult<()> {
        self.run_ahead_valid = false;
        self.apply_boot_config();
        self.emu.load_rom_from_bytes_with_save_path(data, virtual_path, save_path)?;
        self.apply_live_state();
        Ok(())
    }

    pub fn unload(&mut self) {
        self.run_ahead_valid = false;
        self.emu.unload();
        self.stereo_scratch.clear();
    }

    /// Keep the session playable if the final battery flush fails.
    pub fn try_unload(&mut self) -> EmuResult<()> {
        self.emu.try_unload()?;
        self.run_ahead_valid = false;
        self.stereo_scratch.clear();
        Ok(())
    }

    pub fn reset(&mut self) -> EmuResult<()> {
        self.require_loaded()?;
        self.run_ahead_valid = false;
        self.apply_boot_config();
        self.emu.reset();
        self.apply_live_state();
        Ok(())
    }

    pub fn soft_reset(&mut self) -> EmuResult<()> {
        self.require_loaded()?;
        self.run_ahead_valid = false;
        self.emu.soft_reset();
        self.apply_live_state();
        Ok(())
    }

    pub fn apply_input(&mut self, input: &FrameInput) -> EmuResult<()> {
        self.require_loaded()?;
        self.emu.set_buttons1(input.pad[0]);
        self.emu.set_buttons2(input.pad[1]);
        self.emu.set_extra_buttons(input.pad[2], input.pad[3]);
        let bus = self.emu.bus_mut();
        bus.input.set_snes_buttons(input.snes_extra);
        bus.input.mic_active = input.mic_active;
        bus.input.set_keyboard(input.keyboard);
        bus.input.set_mouse(input.mouse_dx, input.mouse_dy, input.mouse_left, input.mouse_right);
        bus.input.set_pointer(0, input.pointer_x, input.pointer_y, input.pointer_trigger);
        let p2 = input.pointer2;
        bus.input.set_pointer(1, p2.x, p2.y, p2.trigger);
        if input.family_trainer_bits != 0xFFFF {
            bus.input.set_mat_buttons(input.family_trainer_bits);
        }
        Ok(())
    }

    pub fn step_frame(&mut self) -> EmuResult<()> {
        self.step_frame_with_video(true)
    }

    pub fn step_frame_with_video(&mut self, render_composite: bool) -> EmuResult<()> {
        self.require_loaded()?;
        self.run_ahead_valid = false;
        self.emu.step_frame_with_video(render_composite);
        Ok(())
    }

    /// Decode the latest completed frame after deferring composite video for one
    /// or more steps. This does not advance the machine or generate more audio.
    pub fn refresh_composite_frame(&mut self) {
        self.emu.refresh_composite_frame();
    }

    /// Generates a speculative run-ahead display frame for the current frame
    /// (after the caller has drained real audio and updated rewind), then
    /// rolls the emulator back cleanly to the real frame state.
    pub fn compute_run_ahead(&mut self, allow: bool) -> EmuResult<bool> {
        self.require_loaded()?;
        self.run_ahead_valid = false;
        let frames = self.live_cfg.run_ahead_frames.min(4);
        if !allow || frames == 0 || self.fds_fast_forward_active() {
            return Ok(false);
        }
        if let Some(size) = self.emu.speculate_run_ahead(
            frames,
            &mut self.run_ahead_state,
            &mut self.run_ahead_pixels,
        )? {
            self.run_ahead_size = size;
            self.run_ahead_valid = true;
            return Ok(true);
        }
        Ok(false)
    }

    pub fn frame_view(&self) -> EmuResult<FrameView<'_>> {
        self.require_loaded()?;
        if self.run_ahead_valid {
            let (width, height) = self.run_ahead_size;
            return Ok(FrameView {
                pixels: &self.run_ahead_pixels,
                width,
                height,
                pitch_pixels: width,
            });
        }
        Ok(self.emu.frame_view())
    }

    /// Uses the standard frame size before media is loaded.
    pub fn framebuffer_size(&self) -> (usize, usize) {
        if self.run_ahead_valid {
            return (self.run_ahead_size.0 as usize, self.run_ahead_size.1 as usize);
        }
        self.emu.framebuffer_size()
    }

    pub fn framebuffer(&self) -> EmuResult<&[u32]> {
        self.require_loaded()?;
        Ok(self.emu.framebuffer())
    }

    pub fn cpu(&self) -> EmuResult<&yukines_core::cpu::Cpu6502> {
        self.require_loaded()?;
        Ok(self.emu.cpu())
    }

    pub fn frame_count(&self) -> i64 {
        if self.emu.is_loaded() {
            self.emu.frame_count()
        } else {
            0
        }
    }

    pub fn lag_count(&self) -> u64 {
        if self.emu.is_loaded() {
            self.emu.lag_count()
        } else {
            0
        }
    }

    pub fn last_frame_lagged(&self) -> bool {
        self.emu.is_loaded() && self.emu.last_frame_lagged()
    }

    pub fn reset_lag_count(&mut self) {
        if self.emu.is_loaded() {
            self.emu.reset_lag_count();
        }
    }

    pub fn target_fps(&self) -> f64 {
        match self.machine().unwrap_or(Machine::Ntsc) {
            Machine::Ntsc => 39_375_000.0 / 655_171.0,
            Machine::Pal | Machine::Dendy => 50.006_978_908_188_6,
        }
    }

    pub fn sample_rate(&self) -> i32 {
        self.live_cfg.sample_rate
    }

    pub fn machine(&self) -> Option<Machine> {
        self.emu.machine.as_ref().map(|core| core.bus.machine)
    }

    pub fn read_audio_i16(&mut self, out: &mut [i16]) -> EmuResult<usize> {
        self.require_loaded()?;
        Ok(self.emu.bus_mut().apu.read_samples(out))
    }

    pub fn read_audio_stereo_frames(&mut self) -> EmuResult<&[i16]> {
        self.read_audio_stereo_frames_mut().map(|frames| &*frames)
    }

    /// Allow host-side PCM filtering without a second per-frame allocation.
    pub fn read_audio_stereo_frames_mut(&mut self) -> EmuResult<&mut [i16]> {
        self.require_loaded()?;
        let stereo = self.emu.bus().apu.stereo;
        let available = self.emu.bus().apu.available();
        let output_len = if stereo { available } else { available * 2 };
        self.stereo_scratch.clear();
        self.stereo_scratch.resize(output_len, 0);
        if stereo {
            let read = self
                .emu
                .bus_mut()
                .apu
                .read_samples(&mut self.stereo_scratch);
            self.stereo_scratch.truncate(read);
        } else {
            let read = self
                .emu
                .bus_mut()
                .apu
                .read_samples(&mut self.stereo_scratch[..available]);
            for index in (0..read).rev() {
                let sample = self.stereo_scratch[index];
                self.stereo_scratch[index * 2] = sample;
                self.stereo_scratch[index * 2 + 1] = sample;
            }
            self.stereo_scratch.truncate(read * 2);
        }
        Ok(&mut self.stereo_scratch)
    }

    /// Saves the full machine state plus the optional frontend lag-counter section.
    pub fn save_state(&self) -> EmuResult<Vec<u8>> {
        self.require_loaded()?;
        self.emu.save_state_with_lag()
    }

    /// Saves the raw core machine state without the optional lag-counter section
    /// (used by fixed-size buffers such as Libretro serialization).
    pub fn save_state_into(&self, dst: &mut Vec<u8>) -> EmuResult<()> {
        self.require_loaded()?;
        self.emu.save_state_into(dst)
    }

    pub fn load_state(&mut self, data: &[u8]) -> EmuResult<()> {
        self.require_loaded()?;
        self.emu.load_state(data)?;
        self.run_ahead_valid = false;
        self.apply_live_state();
        Ok(())
    }

    /// A lower bound for a checkpoint taken now, without serializing it.
    /// Unsupported media still go through the normal save/error path.
    pub fn replay_size_lower_bound(&self) -> usize {
        if self.is_loaded() && !self.emu.is_nsf() {
            self.emu.cart().state_size_lower_bound()
        } else {
            0
        }
    }

    pub fn save_replay_into(&self, dst: &mut Vec<u8>) -> EmuResult<()> {
        self.require_loaded()?;
        self.emu.save_replay_into(dst)
    }

    pub fn save_replay(&self) -> EmuResult<Vec<u8>> {
        let mut bytes = Vec::new();
        self.save_replay_into(&mut bytes)?;
        Ok(bytes)
    }

    pub fn load_replay(&mut self, data: &[u8]) -> EmuResult<()> {
        self.load_replay_with_video(data, true)
    }

    /// When a seek will immediately render another frame, the checkpoint's
    /// intermediate display can stay undecoded until that frame is ready.
    pub fn load_replay_with_video(&mut self, data: &[u8], render_video: bool) -> EmuResult<()> {
        self.require_loaded()?;
        self.emu.load_replay(data)?;
        self.apply_live_state_with_video(render_video);
        Ok(())
    }

    /// Preview never publishes its pixels, filters or speculative frame to the live session.
    pub fn inspect_replay<T>(&mut self, inspect: impl FnOnce(&mut Self) -> Result<T, String>) -> Result<T, String> {
        let live = self.save_replay().map_err(|e| e.to_string())?;
        let output = self.emu.live_output();
        let speculative = self.run_ahead_valid;
        let result = inspect(self);
        // restore_output refreshes the display from the saved live pixels.
        self.load_replay_with_video(&live, false)
            .map_err(|e| e.to_string())?;
        self.emu.restore_output(output);
        self.run_ahead_valid = speculative;
        result
    }

    pub fn rewind_update(&mut self) -> EmuResult<()> {
        self.require_loaded()?;
        self.emu.update_rewind();
        Ok(())
    }

    pub fn rewind_step(&mut self) -> EmuResult<bool> {
        self.require_loaded()?;
        self.run_ahead_valid = false;
        let stepped = self.emu.rewind_step();
        if stepped {
            self.apply_live_state();
        }
        Ok(stepped)
    }

    pub fn rewind_clear(&mut self) {
        self.emu.clear_rewind();
    }

    pub fn rewind_count(&self) -> usize {
        self.emu.rewind_count()
    }

    pub fn set_palette(&mut self, palette: Palette) {
        self.set_palette_with_render(palette, true);
    }

    pub fn set_palette_with_render(&mut self, palette: Palette, render_video: bool) {
        self.palette = palette;
        self.run_ahead_valid = false;
        self.emu.set_palette_with_render(palette, render_video);
    }

    pub fn composite_phases(&self) -> (u8, u8) {
        self.emu.composite_phases()
    }

    pub fn set_composite_phases(&mut self, phase: u8, prev_phase: u8) {
        self.emu.set_composite_phases(phase, prev_phase);
    }

    pub fn save_audio_mixer_state(&self) -> Vec<u8> {
        self.emu.save_audio_mixer_state()
    }

    pub fn validate_audio_mixer_state(data: &[u8]) -> bool {
        yukines_core::Emulator::validate_audio_mixer_state(data)
    }

    pub fn load_audio_mixer_state(&mut self, data: &[u8]) -> bool {
        self.emu.load_audio_mixer_state(data)
    }

    pub fn supports_composite(&self) -> bool {
        self.emu.supports_composite()
    }

    pub fn palette(&self) -> &Palette {
        &self.palette
    }

    pub fn media_kind(&self) -> MediaKind {
        if !self.emu.is_loaded() {
            MediaKind::None
        } else if self.emu.is_nsf() {
            MediaKind::Nsf
        } else if self.emu.is_fds() {
            MediaKind::Fds
        } else if self.emu.is_study_box() {
            MediaKind::StudyBox
        } else {
            MediaKind::Cartridge
        }
    }

    pub fn cart_info(&self) -> Option<CartInfo> {
        let machine = self.emu.machine.as_ref()?;
        let data = &machine.bus.cart.data;
        Some(CartInfo {
            prg_len: data.source_prg_len(),
            chr_len: data.chr.len(),
            mapper_number: data.mapper_number,
            submapper: data.submapper,
            mirroring: match data.mirroring {
                Mirroring::Horizontal => 0,
                Mirroring::Vertical => 1,
                Mirroring::FourScreen => 2,
                Mirroring::SingleLow => 3,
                Mirroring::SingleHigh => 4,
            },
            chr_is_ram: data.chr_is_ram,
            battery: data.battery,
            trainer: data.trainer,
            nes2: data.nes2,
            input_device: data.input_device,
            console_type: data.console_type,
            console_kind: data.console_kind,
            machine_kind: machine.bus.machine,
            media_kind: self.media_kind(),
            rom_crc32: data.rom_crc32,
            fm2_rom_md5: data.fm2_rom_md5,
            rom_path: data.rom_path.clone(),
        })
    }

    /// Identifies hardware variants that share a mapper number.
    pub fn rom_quirk(&self) -> Option<yukines_core::rom::RomQuirk> {
        Some(self.emu.machine.as_ref()?.bus.cart.data.quirk)
    }

    pub fn rom_path(&self) -> Option<&str> {
        self.emu
            .machine
            .as_ref()
            .map(|machine| machine.bus.cart.data.rom_path.as_str())
    }

    pub fn floppy(&self) -> Option<&yukines_core::mappers::common::floppy::FloppyDrive> {
        self.emu.machine.as_ref()?.bus.cart.mapper.floppy()
    }

    pub fn mark_floppy_exported(&mut self, image: &[u8]) {
        if let Some(drive) = self
            .emu
            .machine
            .as_mut()
            .and_then(|m| m.bus.cart.mapper.floppy_mut())
        {
            drive.mark_exported(image);
        }
    }

    pub fn mount_floppy(&mut self, bytes: &[u8], protected: bool) -> EmuResult<()> {
        self.require_loaded()?;
        self.emu
            .cart_mut()
            .mapper
            .floppy_mut()
            .ok_or_else(|| EmuError::invalid_rom("No floppy drive."))?
            .mount(bytes, protected)?;
        self.run_ahead_valid = false;
        self.rewind_clear();
        Ok(())
    }

    pub fn unmount_floppy(&mut self) -> EmuResult<()> {
        self.require_loaded()?;
        self.emu
            .cart_mut()
            .mapper
            .floppy_mut()
            .ok_or_else(|| EmuError::invalid_rom("No floppy drive."))?
            .unmount();
        self.run_ahead_valid = false;
        self.rewind_clear();
        Ok(())
    }

    pub fn insert_floppy(&mut self, inserted: bool) -> EmuResult<()> {
        self.require_loaded()?;
        let drive = self
            .emu
            .cart_mut()
            .mapper
            .floppy_mut()
            .ok_or_else(|| EmuError::invalid_rom("No floppy drive."))?;
        if inserted && drive.image().is_empty() {
            return Err(EmuError::invalid_rom("No floppy image."));
        }
        drive.insert(inserted);
        self.run_ahead_valid = false;
        self.rewind_clear();
        Ok(())
    }

    pub fn set_floppy_write_protected(&mut self, protected: bool) -> EmuResult<()> {
        self.require_loaded()?;
        self.emu
            .cart_mut()
            .mapper
            .floppy_mut()
            .filter(|drive| !drive.image().is_empty())
            .ok_or_else(|| EmuError::invalid_rom("No floppy image."))?
            .set_write_protected(protected);
        self.run_ahead_valid = false;
        self.rewind_clear();
        Ok(())
    }

    pub fn fds_status(&self) -> Option<FdsStatus> {
        self.emu.fds_info().map(
            |(side_count, current_side, pending_side, write_protected)| FdsStatus {
                side_count,
                current_side,
                pending_side,
                write_protected,
            },
        )
    }

    pub fn fds_change_disk(&mut self, side: i32) -> EmuResult<()> {
        self.require_loaded()?;
        self.emu.change_fds_disk(side)
    }

    pub fn fds_insert_disk(&mut self, side: i32) -> EmuResult<()> {
        self.require_loaded()?;
        self.emu.insert_fds_disk(side)
    }

    pub fn fds_eject_disk(&mut self) -> EmuResult<()> {
        self.require_loaded()?;
        self.emu.eject_fds_disk();
        Ok(())
    }

    pub fn fds_switch_next_side(&mut self) -> EmuResult<i32> {
        self.require_loaded()?;
        self.emu.switch_next_fds_side()
    }

    pub fn is_fds_loading(&self) -> bool {
        self.emu.is_fds_loading()
    }

    pub fn fds_fast_forward_active(&self) -> bool {
        self.live_cfg.fds_fast_forward_on_load && self.emu.is_fds_loading()
    }

    pub fn playchoice_seconds(&self) -> Option<u32> {
        self.emu.playchoice_seconds()
    }

    pub fn is_vs_system(&self) -> bool {
        self.emu.is_vs_system()
    }

    /// Two visible VS monitors, excluding the single-screen protection CPU.
    pub fn is_vs_dual(&self) -> bool {
        self.emu.vs_peer().is_some() && self.emu.cart().data.vs_hardware_type == 5
    }

    pub fn dip_switch(&self) -> u8 {
        self.emu.dip_switch()
    }

    pub fn set_dip_switch(&mut self, value: u8) -> bool {
        self.boot_cfg.dip_switch = Some(value);
        self.emu.set_dip_switch(value)
    }

    pub fn insert_vs_coin(&mut self, slot: u8) {
        self.emu.insert_vs_coin(slot);
    }

    pub fn press_vs_service_button(&mut self) {
        self.emu.press_vs_service_button();
    }

    pub fn has_study_box_tape(&self) -> bool {
        self.emu.has_study_box_tape()
    }

    pub fn study_box_load_tape(&mut self, path: &str) -> EmuResult<()> {
        self.require_loaded()?;
        self.emu.load_study_box_tape(path)?;
        self.apply_live_state();
        Ok(())
    }

    pub fn study_box_eject_tape(&mut self) -> EmuResult<()> {
        self.require_loaded()?;
        self.emu.eject_study_box_tape();
        self.apply_live_state();
        Ok(())
    }

    /// Frame-rate poll without cloning the track list or embedded patch data.
    pub fn nsf_progress(&self) -> Option<(i32, u64)> {
        self.emu.nsf.as_ref().map(|nsf| (nsf.current_song, nsf.elapsed_ms))
    }

    /// Last frame's 0–15 levels for pulse 1, pulse 2, triangle, noise, DMC,
    /// VRC6, VRC7, FDS, MMC5, N163 and Sunsoft 5B. Zero outside music playback.
    pub fn nsf_channel_levels(&self) -> [u8; 11] {
        self.emu.nsf.as_ref().map_or([0; 11], |nsf| nsf.channel_levels(&self.emu.bus().apu))
    }

    pub fn nsf_info(&self) -> Option<NsfInfo> {
        self.emu.nsf.as_ref().map(|nsf| NsfInfo {
            total_songs: nsf.header.total_songs,
            current_song: nsf.current_song,
            expansion_flags: nsf.header.chips,
            version: nsf.header.version,
            features: nsf.header.features,
            metadata: nsf.header.metadata.clone(),
            playback: nsf.playback,
            elapsed_ms: nsf.elapsed_ms,
            duration_ms: nsf.timing().0,
            fade_ms: nsf.timing().1,
            title: nsf.header.title.clone(),
            artist: nsf.header.artist.clone(),
            copyright: nsf.header.copyright.clone(),
        })
    }

    pub fn nsf_select_song(&mut self, song: i32) -> EmuResult<()> {
        let total = self
            .emu.nsf.as_ref()
            .ok_or_else(|| EmuError::Unsupported("Open an NSF/NSFE image first.".to_string()))?
            .header.total_songs;
        if !(1..=total).contains(&song) {
            return Err(EmuError::Unsupported(format!(
                "NSF song must be in 1..={total}."
            )));
        }
        self.emu.nsf_select_song(song);
        Ok(())
    }

    pub fn set_cheats(&mut self, cheats: Vec<Cheat>) {
        self.emu.set_cheats(cheats);
    }

    /// Inspect unpatched CPU memory without triggering mapper read side effects.
    pub fn cheat_memory(&self) -> EmuResult<impl Fn(u16) -> u8 + '_> {
        self.require_loaded()?;
        let bus = self.emu.bus();
        Ok(move |address| bus.peek(address))
    }

    pub fn save_battery_disk(&self) -> EmuResult<()> {
        self.require_loaded()?;
        self.emu.save_battery_disk()
    }

    pub fn has_peripheral_storage(&self) -> bool {
        self.emu.has_peripheral_storage()
    }

    pub fn save_peripheral_storage_disk(&self) -> EmuResult<()> {
        self.emu.save_peripheral_storage_disk()
    }

    pub fn has_save_ram(&self) -> bool {
        self.emu.machine.as_ref().is_some_and(|machine| {
            machine.bus.cart.data.battery || machine.bus.cart.mapper.write_battery_blocks(None) != 0
        })
    }

    /// Contiguous CPU work RAM and the byte count of its persistent prefix.
    /// Do not expose reserved allocation padding, Flash files or mapper registers.
    pub fn work_ram_window_mut(&mut self) -> Option<(&mut [u8], usize)> {
        let media = self.media_kind();
        let cart = &mut self.emu.machine.as_mut()?.bus.cart;
        let data = &mut cart.data;
        if media == MediaKind::Fds {
            return Some((data.wram.get_mut(..0x8000)?, 0));
        }
        let stock_mmc3 = data.mapper_number == 4 && !(data.nes2 && data.submapper == 1);
        if media != MediaKind::Cartridge || (!cart.mapper.wram_enabled() && !stock_mmc3) {
            return None;
        }
        let declared = data.prg_ram_size + data.prg_ram_save_size;
        let size = if declared == 0 && (!data.nes2 || data.battery) {
            8192
        } else {
            declared.min(8192)
        };
        let size = size.min(data.wram.len());
        let saved = data.saved_work_ram_len(size);
        (size > 0).then_some((&mut data.wram[..size], saved))
    }

    pub fn banked_work_ram(&self) -> Option<&[u8]> {
        let cart = &self.emu.machine.as_ref()?.bus.cart;
        let data = &cart.data;
        if data.nes2 && !data.battery && data.prg_ram_size + data.prg_ram_save_size == 0 {
            return None;
        }
        cart.mapper.banked_work_ram(data)
    }

    pub fn extra_cpu_ram_mut(&mut self) -> Option<(u16, &mut [u8])> {
        self.emu.machine.as_mut()?.bus.cart.mapper.extra_cpu_ram()
    }

    pub fn has_direct_save_ram(&self) -> bool {
        self.direct_save_ram().is_some()
    }

    pub fn direct_save_ram(&self) -> Option<&[u8]> {
        let cart = &self.emu.machine.as_ref()?.bus.cart;
        let len = cart.direct_save_ram_len()?;
        Some(&cart.data.wram[..len])
    }

    pub fn direct_save_ram_mut(&mut self) -> Option<&mut [u8]> {
        let cart = &mut self.emu.machine.as_mut()?.bus.cart;
        let len = cart.direct_save_ram_len()?;
        Some(&mut cart.data.wram[..len])
    }

    pub fn export_battery_bytes(&self) -> EmuResult<Vec<u8>> {
        let mut bytes = Vec::new();
        self.export_battery_bytes_into(&mut bytes)?;
        Ok(bytes)
    }

    /// Replace the previous export, including when the cartridge has no save RAM.
    pub fn export_battery_bytes_into(&self, dst: &mut Vec<u8>) -> EmuResult<()> {
        self.require_loaded()?;
        if self.has_save_ram() {
            self.emu.bus().cart.battery_bytes_into(dst);
        } else {
            dst.clear();
        }
        Ok(())
    }

    pub fn import_battery_bytes(&mut self, data: &[u8]) -> EmuResult<()> {
        self.require_loaded()?;
        self.emu.bus_mut().cart.load_battery_bytes(data)
    }

    pub fn system_ram(&self) -> EmuResult<&[u8; 0x800]> {
        self.require_loaded()?;
        Ok(self.emu.bus().ram.first_chunk().unwrap())
    }

    pub fn system_ram_mut(&mut self) -> EmuResult<&mut [u8; 0x800]> {
        self.require_loaded()?;
        Ok(self.emu.bus_mut().ram.first_chunk_mut().unwrap())
    }

    /// Contiguous CPU RAM, or an empty slice when no media is loaded.
    pub fn system_ram_slice(&self) -> &[u8] {
        if self.emu.is_loaded() {
            let bus = self.emu.bus();
            &bus.ram[..bus.ram_len()]
        } else {
            &[]
        }
    }

    /// Mutable view of the CPU RAM exposed by [`Self::system_ram_slice`].
    pub fn system_ram_slice_mut(&mut self) -> &mut [u8] {
        if self.emu.is_loaded() {
            let bus = self.emu.bus_mut();
            let len = bus.ram_len();
            &mut bus.ram[..len]
        } else {
            &mut []
        }
    }

    fn require_loaded(&self) -> EmuResult<()> {
        if self.emu.is_loaded() {
            Ok(())
        } else {
            Err(EmuError::Unsupported("No media loaded.".to_string()))
        }
    }
}
