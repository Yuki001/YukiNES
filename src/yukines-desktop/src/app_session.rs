use crate::config::{atomic_write, Config, GameProfile, MediaPaths};
use crate::nsf_screen::{NsfFrame, NsfPanel, NsfScreenState, SPECTRUM_BAR_COUNT};
use crate::ui::cheat_finder::CheatFinder;
use sevenz_rust2::{Archive, BlockDecoder, Password};
use sha2::{Digest, Sha256};
use std::ffi::OsString;
use std::fs;
use std::io::{self, BufRead, BufReader, Read, Seek};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use yukines_bridge::tools::{self, CheatFile, Palette};
use yukines_bridge::{
    BootConfig, DriveUnit, ExpansionDevice, FdsStatus, HostSession, LiveConfig, MediaKind, TapeFormat,
    TapeStatus,
};

pub const MEDIA_FILTER: &str =
    "*.nes;*.bin;*.unf;*.unif;*.fds;*.qd;*.nsf;*.nsfe;*.studybox;*.zip;*.7z";

/// Stable save identity for the unpacked, unpatched image. Images up to 1 MiB
/// contribute every byte. Larger ones contribute 65 evenly spaced KiB.
pub fn battery_filename(path: &Path, raw: &[u8]) -> OsString {
    const BLOCK: usize = 1024;
    const INTERVALS: usize = 64;
    let mut hash = Sha256::new();
    hash.update((raw.len() as u64).to_le_bytes());
    if raw.len() <= 1024 * 1024 {
        hash.update(raw);
    } else {
        for i in 0..=INTERVALS {
            let start = ((raw.len() - BLOCK) as u64 * i as u64 / INTERVALS as u64) as usize;
            hash.update(&raw[start..start + BLOCK]);
        }
    }
    let digest = format!("{:x}", hash.finalize());
    let mut name = path.file_stem().unwrap_or_default().to_os_string();
    name.push(format!("-{}.sav", &digest[..16]));
    name
}

/// The drive stays connected even while its disk is ejected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FloppyStatus {
    pub unit: DriveUnit,
    pub inserted: bool,
    pub has_disk: bool,
    pub write_protected: bool,
}

/// Reliable per-ROM identity for the RTA HUD, captured only on load/reset
/// from the cartridge header already parsed by the bridge.
#[derive(Clone, Debug, Default)]
pub struct RtaMediaInfo {
    pub rom_name: Option<String>,
    pub crc32: Option<u32>,
    pub mapper: Option<u16>,
    /// Only available for NES 2.0 images; never fabricate a zero submapper.
    pub submapper: Option<u8>,
    pub region: Option<String>,
    pub cheat_count: Option<usize>,
}

#[derive(Clone, Default)]
pub struct MediaStatus {
    pub path: Option<PathBuf>,
    pub rta: Option<RtaMediaInfo>,
    paths: Option<Arc<MediaPaths>>,
    profile: Option<Arc<GameProfile>>,
    pub archived: bool,
    pub patched: bool,
    pub movie_recording: bool,
    pub movie_playing: bool,
    pub movie_read_only: bool,
    pub target_fps: f64,
    pub region: String,
    pub fds: Option<FdsStatus>,
    pub floppy: Option<FloppyStatus>,
    pub is_vs_system: bool,
    pub is_vs_dual: bool,
    pub playchoice_seconds: Option<u32>,
    pub dip_switch: u8,
    pub study_box: bool,
    pub tape: bool,
    pub has_barcode_reader: bool,
    pub keyboard_device: Option<ExpansionDevice>,
    pub expansion_device: Option<ExpansionDevice>,
    pub snes_ports: [bool; 2],
    pub mouse_ports: [Option<yukines_bridge::MouseKind>; 2],
    pub has_mouse: bool,
    pub has_light_gun: bool,
    pub has_data_recorder: bool,
    pub tape_status: TapeStatus,
    pub tape_has_destination: bool,
    pub four_players: bool,
    pub song: Option<(i32, i32)>,
    pub nsf_title: String,
    pub nsf_artist: String,
    pub nsf_copyright: String,
    pub nsf_elapsed_ms: u64,
    pub nsf_duration_ms: Option<u32>,
    pub nsf_fade_ms: u32,
    pub nsf_shuffle: bool,
    pub nsf_repeat: bool,
    pub nsf_expansion_flags: u8,
    pub nsf_channel_levels: [u8; 11],
}

impl MediaStatus {
    pub fn nsf_frame(&self, spectrum: &[f32; SPECTRUM_BAR_COUNT]) -> Option<Box<NsfFrame>> {
        let (song, total_songs) = self.song?;
        Some(Box::new(NsfFrame {
            panel: NsfPanel {
                state: NsfScreenState {
                    title: self.nsf_title.clone(),
                    artist: self.nsf_artist.clone(),
                    copyright: self.nsf_copyright.clone(),
                    song,
                    total_songs,
                    elapsed_secs: (self.nsf_elapsed_ms / 1000) as f64,
                    paused: false,
                    shuffle: self.nsf_shuffle,
                    repeat: self.nsf_repeat,
                    expansion_flags: self.nsf_expansion_flags,
                },
                duration_ms: self.nsf_duration_ms,
                fade_ms: self.nsf_fade_ms,
                language: crate::i18n::current_code(),
                tip: None,
            },
            spectrum: *spectrum,
            channel_levels: self.nsf_channel_levels,
            elapsed_ms: self.nsf_elapsed_ms,
        }))
    }

    pub fn has_game_profile(&self) -> bool {
        self.profile.as_ref().is_some_and(|p| p.video.is_some() || p.settings().is_some())
    }

    /// Only the port device names are read here. The input router still uses
    /// the host's active physical controllers and key bindings.
    pub fn port_settings<'a>(&'a self, global: &'a Config) -> &'a Config {
        self.profile.as_ref().and_then(|p| p.settings()).unwrap_or(global)
    }

    pub fn cheat_path(&self) -> Option<&Path> {
        self.paths.as_ref().map(|p| p.cheats.as_path())
    }

    pub fn effective(&self, config: &Config, skin: Option<(&str, Option<i32>)>) -> Config {
        config.effective_with_profile(skin, self.profile.as_deref())
    }

    fn paths(&self) -> Result<&MediaPaths, String> {
        self.paths.as_deref().ok_or_else(|| crate::i18n::t("status.err_open_rom"))
    }

    fn load_profile(&mut self, config: &Config, rom: &Path) -> Result<(), String> {
        let path = &self.paths()?.profile;
        self.profile = match fs::read(path) {
            Ok(bytes) => GameProfile::decode(&bytes, config, rom)
                .map_err(|e| format!("{}: {e}", path.display()))?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => GameProfile::legacy(config, rom),
            Err(e) => return Err(format!("{}: {e}", path.display())),
        }.map(Arc::new);
        Ok(())
    }

    fn store_profile(&mut self, profile: Option<GameProfile>, mask_legacy: bool) -> Result<(), String> {
        let path = &self.paths()?.profile;
        // An explicit null masks a shared legacy entry for just this image.
        let result = if profile.is_some() || mask_legacy {
            let bytes = serde_json::to_vec_pretty(&profile).map_err(|e| e.to_string())?;
            if let Some(dir) = path.parent() {
                fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
            }
            atomic_write(path, &bytes)
        } else {
            match fs::remove_file(path) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
                result => result,
            }
        };
        result.map_err(|e| format!("{}: {e}", path.display()))?;
        self.profile = profile.map(Arc::new);
        Ok(())
    }

    pub fn update_game_profile(&mut self, config: &Config, save: bool) -> Result<(), String> {
        let profile = save.then(|| GameProfile::capture(&self.effective(config, None)));
        let legacy = self.path.as_deref().and_then(|rom| GameProfile::legacy(config, rom));
        self.store_profile(profile, legacy.is_some())
    }

    pub fn save_game_dip(&mut self, value: u8) -> Result<(), String> {
        let profile = GameProfile::with_dip(self.profile.as_deref(), value);
        self.store_profile(Some(profile), false)
    }

    /// Route fields from an effective settings dialog back to their owners.
    /// A failed profile write leaves both the active and global settings intact.
    pub fn commit_settings(&mut self, mut edited: Config, global: &Config) -> Result<Config, String> {
        if self.has_game_profile() {
            let profile = GameProfile::capture(&edited);
            self.store_profile(Some(profile), false)?;
            edited.retain_global_game_settings(global);
        } else {
            edited.retain_global_dip(global);
        }
        Ok(edited)
    }

    fn slot_path(&self, slot: u8, save: bool) -> Option<PathBuf> {
        let extension = format!("slot{slot}.state");
        let path = self.paths.as_ref()?.states.with_extension(&extension);
        // Legacy slots include the original extension, e.g. game.zip.slot3.state.
        // Never redirect writes or hide an inaccessible new file.
        if !save && matches!(path.try_exists(), Ok(false)) {
            let mut legacy = self.path.as_ref()?.as_os_str().to_os_string();
            legacy.push(".");
            legacy.push(extension);
            if Path::new(&legacy).is_file() {
                return Some(legacy.into());
            }
        }
        Some(path)
    }

    /// A missing slot can be reported before interrupting a movie or prompting
    /// to discard disk changes. Let inaccessible or corrupt files fail on load.
    pub fn slot_is_empty(&self, slot: u8) -> bool {
        self.slot_path(slot, false)
            .is_some_and(|path| matches!(path.try_exists(), Ok(false)))
    }

    pub fn slots_used(&self) -> [bool; 10] {
        std::array::from_fn(|slot| {
            self.slot_path(slot as u8, false).is_some_and(|path| path.is_file())
        })
    }
}

/// Read the payload once, before any changes to the running session.
pub struct PreparedMedia {
    path: PathBuf,
    raw: Vec<u8>,
    archived: bool,
    patches: Vec<PathBuf>,
    selected: Option<usize>,
    boot: BootConfig,
}

impl PreparedMedia {
    pub fn read(
        path: PathBuf,
        boot: &BootConfig,
        require_study_bios: bool,
    ) -> Result<Self, String> {
        let (raw, archived) = read_media(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        if require_study_bios
            && tools::InesHeader::parse(&raw)
                .map(|header| header.mapper)
                .ok()
                != Some(186)
        {
            return Err("The Study Box BIOS must be an iNES ROM using mapper 186.".into());
        }
        let patches = if boot.auto_patch && raw.starts_with(b"NES\x1a") {
            tools::find_auto_patches(&path).map_err(|e| e.to_string())?
        } else {
            Vec::new()
        };
        let selected = (!patches.is_empty()).then_some(0);
        Ok(Self {
            path,
            raw,
            archived,
            patches,
            selected,
            boot: boot.clone(),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn patches(&self) -> &[PathBuf] {
        &self.patches
    }

    pub fn select(&mut self, index: Option<usize>) -> Result<(), String> {
        if index.is_some_and(|i| i >= self.patches.len()) {
            return Err(crate::i18n::t("dialog.patch.invalid"));
        }
        self.selected = index;
        Ok(())
    }
}

fn apply_sidecar(raw: &[u8], patch: &Path) -> Result<Vec<u8>, String> {
    if tools::patch_format(patch).is_none() {
        return Err(crate::i18n::t("dialog.patch.invalid"));
    }
    tools::apply_patch_by_path(raw, patch).map_err(|e| format!("{}: {e}", patch.display()))
}

pub struct AppSession {
    pub host: HostSession,
    pub finder: CheatFinder,
    pub media: MediaStatus,
    raw: Vec<u8>,
    save_dir: Option<PathBuf>,
    tape_destination: Option<(PathBuf, TapeFormat)>,
    cheat_count: Option<usize>,
}

impl Default for AppSession {
    fn default() -> Self {
        Self::new()
    }
}

impl AppSession {
    pub fn new() -> Self {
        Self {
            host: HostSession::new(),
            finder: CheatFinder::default(),
            media: MediaStatus::default(),
            raw: Vec::new(),
            save_dir: None,
            tape_destination: None,
            cheat_count: None,
        }
    }

    pub fn with_save_dir(dir: PathBuf) -> Self {
        Self {
            save_dir: Some(dir),
            ..Self::new()
        }
    }

    pub fn open(
        &mut self,
        path: PathBuf,
        boot: &BootConfig,
        live: LiveConfig,
        palette: Palette,
        require_study_bios: bool,
    ) -> Result<(), String> {
        let prepared = PreparedMedia::read(path, boot, require_study_bios)?;
        self.open_with(prepared, &Config::default(), |_, _| Ok((live, palette)))
    }

    /// Resolve the image-specific settings before starting the machine. A broken
    /// preferences file is reported to the caller without preventing playback.
    pub fn open_configured(
        &mut self,
        path: PathBuf,
        boot: &BootConfig,
        config: &Config,
        require_study_bios: bool,
    ) -> Result<Option<String>, String> {
        self.open_prepared(PreparedMedia::read(path, boot, require_study_bios)?, config)
    }

    pub fn open_prepared(
        &mut self,
        prepared: PreparedMedia,
        config: &Config,
    ) -> Result<Option<String>, String> {
        let mut warning = None;
        self.open_with(prepared, config, |media, boot| {
            let rom = media.path.clone().ok_or_else(|| crate::i18n::t("status.err_open_rom"))?;
            warning = media.load_profile(config, &rom).err();
            let effective = media.effective(config, None);
            if media.profile.as_ref().and_then(|profile| profile.settings()).is_some() {
                effective.apply_game_boot(boot);
            } else if media.profile.as_ref().is_some_and(|p| p.dip_switch.is_some())
                || config.legacy_dip(&rom).is_some()
            {
                // A cleared profile can mask the old name-based DIP setting.
                boot.dip_switch = effective.value("DipSwitch").as_i64().map(|v| v.clamp(0, 255) as u8);
            }
            let colors = match palette(&effective) {
                Ok(colors) => colors,
                Err(error) if media.has_game_profile() => {
                    warning = Some(error);
                    if let Some(profile) = &mut media.profile {
                        Arc::make_mut(profile).reset_palette();
                    }
                    tools::palette_preset(0).unwrap_or_default()
                }
                Err(error) => return Err(error),
            };
            Ok((effective.live(), colors))
        })?;
        Ok(warning)
    }

    fn open_with(
        &mut self,
        prepared: PreparedMedia,
        config: &Config,
        configure: impl FnOnce(&mut MediaStatus, &mut BootConfig) -> Result<(LiveConfig, Palette), String>,
    ) -> Result<(), String> {
        let PreparedMedia { path, raw, archived, patches, selected, mut boot } = prepared;
        let patched = selected.map(|index| apply_sidecar(&raw, &patches[index])).transpose()?;
        let save_dir = match &self.save_dir {
            Some(dir) => dir.clone(),
            None => crate::installation::Installation::current()?.data.join("Save"),
        };
        let paths = Arc::new(MediaPaths::new(config, &save_dir, &path, &battery_filename(&path, &raw)));
        let mut media = MediaStatus {
            path: Some(path.clone()),
            paths: Some(paths.clone()),
            archived,
            patched: patched.as_ref().is_some_and(|data| *data != raw),
            ..MediaStatus::default()
        };
        let (live, palette) = configure(&mut media, &mut boot)?;
        self.install(
            patched.as_deref().unwrap_or(&raw),
            &path,
            &paths,
            &boot,
            live,
            palette,
        )?;
        self.media = media;
        self.raw = raw;
        self.refresh();
        Ok(())
    }

    pub fn patch(&mut self, patch: &Path) -> Result<(), String> {
        let path = self
            .media
            .path
            .clone()
            .ok_or_else(|| crate::i18n::t("status.err_open_rom"))?;
        let patched = apply_sidecar(&self.raw, patch)?;
        let paths = self.media.paths()?.clone();
        self.install(
            &patched,
            &path,
            &paths,
            &self.host.boot_config().clone(),
            self.host.live_config().clone(),
            *self.host.palette(),
        )?;
        self.media.patched = true;
        self.refresh();
        Ok(())
    }

    fn install(
        &mut self,
        data: &[u8],
        path: &Path,
        paths: &MediaPaths,
        boot: &BootConfig,
        live: LiveConfig,
        palette: Palette,
    ) -> Result<(), String> {
        if self.host.has_save_ram() || self.host.has_peripheral_storage() {
            self.host.save_battery_disk().map_err(|e| e.to_string())?;
        }
        // Stage the replacement so a bad patch, image or BIOS leaves the current machine playable.
        let mut next = HostSession::new();
        next.set_boot_config(boot.clone());
        next.set_live_config(live).map_err(|e| e.to_string())?;
        next.set_palette(palette);
        next.load_bytes_with_save_path(data, &path.to_string_lossy(), Some(paths.battery.clone()))
            .map_err(|e| format!("{}: {e}", path.display()))?;
        let cheat_path = &paths.cheats;
        let mut cheat_count = None;
        match fs::read_to_string(cheat_path) {
            Ok(text) => {
                let cheats = CheatFile::parse(&text).cheats;
                cheat_count = Some(cheats.len());
                next.set_cheats(cheats);
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(format!("{}: {error}", cheat_path.display())),
        }
        self.stop_tape(None)?;
        self.host = next;
        self.cheat_count = cheat_count;
        self.finder = CheatFinder::default();
        Ok(())
    }

    /// Raw (un-patched) media bytes, used by the header editor.
    pub fn raw_bytes(&self) -> &[u8] {
        &self.raw
    }

    pub fn refresh(&mut self) {
        self.media.target_fps = if self.host.is_loaded() {
            self.host.target_fps()
        } else {
            0.0
        };
        self.media.region = self
            .host
            .machine()
            .map(|machine| format!("{machine:?}"))
            .unwrap_or_default();
        self.media.rta = self.host.cart_info().and_then(|cart| {
            (cart.media_kind == MediaKind::Cartridge).then(|| RtaMediaInfo {
                rom_name: self
                    .media
                    .path
                    .as_deref()
                    .and_then(Path::file_stem)
                    .and_then(|stem| stem.to_str())
                    .filter(|stem| !stem.is_empty())
                    .map(str::to_owned),
                crc32: Some(cart.rom_crc32),
                mapper: Some(cart.mapper_number),
                submapper: cart.nes2.then_some(cart.submapper),
                region: (!self.media.region.is_empty()).then(|| self.media.region.clone()),
                cheat_count: self.cheat_count,
            })
        });
        self.media.fds = self.host.fds_status();
        self.media.floppy = self.host.floppy().map(|drive| FloppyStatus {
            unit: drive.unit(),
            inserted: drive.inserted(),
            has_disk: !drive.image().is_empty(),
            write_protected: drive.write_protected(),
        });
        self.media.is_vs_system = self.host.is_vs_system();
        self.media.is_vs_dual = self.host.is_vs_dual();
        self.media.playchoice_seconds = self.host.playchoice_seconds();
        self.media.dip_switch = self.host.dip_switch();
        self.media.study_box = self.host.media_kind() == MediaKind::StudyBox;
        self.media.tape = self.host.has_study_box_tape();
        self.media.has_barcode_reader = self.host.has_barcode_reader();
        self.media.keyboard_device = self.host.keyboard_device();
        self.media.expansion_device = self.host.expansion_device();
        self.media.snes_ports = self.host.snes_ports();
        self.media.mouse_ports = self.host.mouse_ports();
        self.media.has_mouse = self.host.has_mouse();
        self.media.has_light_gun = self.host.has_light_gun();
        self.media.has_data_recorder = self.host.has_tape();
        self.media.tape_status = self.host.tape_status();
        self.media.tape_has_destination = self.tape_destination.is_some();
        self.media.four_players =
            self.host.controller_mode().has_four_players() || self.media.is_vs_dual;
        let nsf = self.host.nsf_info();
        self.media.song = nsf
            .as_ref()
            .map(|info| (info.current_song, info.total_songs));
        let track = nsf.as_ref().and_then(|i| i.metadata.track(i.current_song));
        let label = track.map(|t| t.label.as_str()).filter(|s| !s.is_empty());
        let author = track.map(|t| t.author.as_str()).filter(|s| !s.is_empty());
        self.media.nsf_title = label.or_else(|| nsf.as_ref().map(|i| i.title.as_str()))
            .unwrap_or_default().to_owned();
        self.media.nsf_artist = author.or_else(|| nsf.as_ref().map(|i| i.artist.as_str()))
            .unwrap_or_default().to_owned();
        self.media.nsf_copyright = nsf.as_ref().map(|i| {
            if label.is_some() && !i.title.is_empty() {
                if i.copyright.is_empty() {
                    i.title.clone()
                } else {
                    format!("{} · {}", i.title, i.copyright)
                }
            } else {
                i.copyright.clone()
            }
        }).unwrap_or_default();
        self.media.nsf_elapsed_ms = nsf.as_ref().map_or(0, |i| i.elapsed_ms);
        self.media.nsf_duration_ms = nsf.as_ref().and_then(|i| i.duration_ms);
        self.media.nsf_fade_ms = nsf.as_ref().map_or(0, |i| i.fade_ms);
        self.media.nsf_shuffle = nsf.as_ref().is_some_and(|i| i.playback.shuffle);
        self.media.nsf_repeat = nsf.as_ref().is_some_and(|i| i.playback.repeat);
        self.media.nsf_expansion_flags = nsf.as_ref().map_or(0, |i| i.expansion_flags);
        self.media.nsf_channel_levels = self.host.nsf_channel_levels();
    }

    pub fn play_tape(&mut self, path: &Path, format: TapeFormat) -> Result<(), String> {
        let bytes = fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        self.stop_tape(None)?;
        self.host.play_tape(format, &bytes).map_err(|e| e.to_string())
    }

    pub fn record_tape(&mut self, path: PathBuf, format: TapeFormat) -> Result<(), String> {
        self.stop_tape(None)?;
        self.host.record_tape().map_err(|e| e.to_string())?;
        self.tape_destination = Some((path, format));
        Ok(())
    }

    pub fn stop_tape(&mut self, destination: Option<(PathBuf, TapeFormat)>) -> Result<(), String> {
        if self.host.tape_status() == TapeStatus::Recording {
            let (path, format) = destination.as_ref().or(self.tape_destination.as_ref())
                .ok_or_else(|| crate::i18n::t("status.tape_choose_destination"))?;
            if let Some(bytes) = self.host.recorded_tape(*format) {
                atomic_write(path, &bytes).map_err(|e| format!("{}: {e}", path.display()))?;
            }
        }
        self.host.stop_tape();
        self.tape_destination = None;
        Ok(())
    }

    pub fn unload(&mut self) -> Result<(), String> {
        self.stop_tape(None)?;
        self.host.try_unload().map_err(|e| e.to_string())?;
        self.finder = CheatFinder::default();
        self.raw.clear();
        self.media = MediaStatus::default();
        Ok(())
    }

    pub fn state(&mut self, path: Option<PathBuf>, slot: u8, save: bool) -> Result<(), String> {
        let quick = path.is_none();
        let path = path
            .or_else(|| self.media.slot_path(slot, save))
            .ok_or("Open a ROM before accessing save states.")?;
        if save {
            let bytes = self.host.save_state().map_err(|e| e.to_string())?;
            self.host.save_peripheral_storage_disk().map_err(|e| e.to_string())?;
            if quick {
                if let Some(dir) = path.parent() {
                    fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
                }
            }
            atomic_write(&path, &bytes).map_err(|e| format!("{}: {e}", path.display()))
        } else {
            let data = fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            if self.host.tape_status() == TapeStatus::Recording {
                self.stop_tape(None)?;
            }
            self.host.load_state(&data).map_err(|e| e.to_string())?;
            self.host.rewind_clear();
            Ok(())
        }
    }
}

pub fn palette(config: &Config) -> Result<Palette, String> {
    let name = match config.text("PaletteName", "Default") {
        "Firebrandx Nostalgia" => "Firebrandx Nostalgia (FBX)",
        "From File" => {
            let path = config.text("PaletteFile", "");
            let data = fs::read(path).map_err(|e| format!("{path}: {e}"))?;
            return tools::palette_from_pal(&data).map_err(|e| e.to_string());
        }
        name => name,
    };
    Ok(tools::PALETTE_PRESETS
        .iter()
        .find(|preset| preset.name == name)
        .map(|preset| (preset.load)())
        .unwrap_or_default())
}

fn read_media(path: &Path) -> Result<(Vec<u8>, bool), String> {
    let mut source = BufReader::new(fs::File::open(path).map_err(|e| e.to_string())?);
    let signature = source.fill_buf().map_err(|e| e.to_string())?;
    if signature.starts_with(b"PK") {
        return read_zip(source).map(|bytes| (bytes, true));
    }
    if signature.starts_with(b"7z\xbc\xaf\x27\x1c") {
        return read_7z(source).map(|bytes| (bytes, true));
    }
    let mut raw = Vec::new();
    source.read_to_end(&mut raw).map_err(|e| e.to_string())?;
    Ok((raw, false))
}

fn is_rom_entry(name: &str) -> bool {
    Path::new(name)
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            ["nes", "unf", "unif", "fds", "qd", "nsf", "nsfe", "studybox"]
                .iter()
                .any(|kind| ext.eq_ignore_ascii_case(kind))
        })
}

fn read_zip(source: impl Read + Seek) -> Result<Vec<u8>, String> {
    let mut zip = zip::ZipArchive::new(source).map_err(|e| format!("Invalid ZIP: {e}"))?;
    for index in 0..zip.len() {
        let entry = zip.by_index_raw(index).map_err(|e| e.to_string())?;
        if !entry.is_file() || entry.size() == 0 || !is_rom_entry(entry.name()) {
            continue;
        }
        drop(entry);
        let mut entry = zip.by_index(index).map_err(|e| e.to_string())?;
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes).map_err(|e| e.to_string())?;
        return Ok(bytes);
    }
    Err("ZIP contains no supported ROM".into())
}

fn read_7z(mut source: impl Read + Seek) -> Result<Vec<u8>, String> {
    let password = Password::empty();
    let archive = Archive::read(&mut source, &password).map_err(|e| format!("Invalid 7z: {e}"))?;
    let (index, selected) = archive
        .files
        .iter()
        .enumerate()
        .find(|(_, entry)| {
            entry.has_stream && !entry.is_directory && entry.size > 0 && is_rom_entry(&entry.name)
        })
        .ok_or("7z contains no supported ROM")?;
    let block = archive.stream_map.file_block_index[index].ok_or("Invalid 7z ROM entry")?;
    let mut bytes = Vec::new();
    BlockDecoder::new(1, block, &archive, &password, &mut source)
        .for_each_entries(&mut |entry, reader| {
            if std::ptr::eq(entry, selected) {
                reader.read_to_end(&mut bytes)?;
                return Ok(false);
            }
            // In a solid archive, decode the earlier entries in this block in order.
            io::copy(reader, &mut io::sink())?;
            Ok(true)
        })
        .map_err(|e| format!("Cannot read 7z ROM {}: {e}", selected.name))?;
    if bytes.len() as u64 != selected.size {
        return Err(format!("Incomplete 7z ROM: {}", selected.name));
    }
    Ok(bytes)
}
