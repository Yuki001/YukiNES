//! Data folders use the configuration directory as their base. They are never
//! resolved against the last file picker's working directory.
use super::Config;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DataDirectory {
    Battery,
    States,
    Profiles,
    Cheats,
    Screenshots,
    Avi,
    Wav,
}

impl DataDirectory {
    pub const ALL: [Self; 7] = [
        Self::Battery,
        Self::States,
        Self::Profiles,
        Self::Cheats,
        Self::Screenshots,
        Self::Avi,
        Self::Wav,
    ];

    fn key(self) -> &'static str {
        match self {
            Self::Battery => "Battery",
            Self::States => "States",
            Self::Profiles => "Profiles",
            Self::Cheats => "Cheats",
            Self::Screenshots => "Screenshots",
            Self::Avi => "Avi",
            Self::Wav => "Wav",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Battery => "settings.paths.battery",
            Self::States => "settings.paths.states",
            Self::Profiles => "settings.paths.profiles",
            Self::Cheats => "settings.paths.cheats",
            Self::Screenshots => "settings.paths.screenshots",
            Self::Avi => "settings.paths.avi",
            Self::Wav => "settings.paths.wav",
        }
    }

    pub fn configured(self, config: &Config) -> &str {
        config.value("DataDirectories")[self.key()]
            .as_str()
            .unwrap_or("")
            .trim()
    }

    pub fn set(self, config: &mut Config, value: &str) {
        let mut entries = config
            .value("DataDirectories")
            .as_object()
            .cloned()
            .unwrap_or_default();
        if value.trim().is_empty() {
            entries.remove(self.key());
        } else {
            entries.insert(self.key().into(), value.trim().into());
        }
        if entries.is_empty() {
            config.0.remove("DataDirectories");
        } else {
            config.set("DataDirectories", entries);
        }
    }

    /// None retains the original host default, including ROM-side cheat files.
    pub fn resolve(self, config: &Config, base: &Path) -> Option<PathBuf> {
        let path = self.configured(config);
        (!path.is_empty()).then(|| base.join(path))
    }

    /// Only an explicit save action may create the selected folder.
    pub fn for_dialog(
        self,
        config: &Config,
        base: &Path,
        save: bool,
    ) -> Result<Option<PathBuf>, String> {
        let Some(dir) = self.resolve(config, base) else {
            return Ok(None);
        };
        if save {
            std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        Ok(Some(dir))
    }
}

/// Immutable destinations are selected before loading a cartridge. Manual
/// patches, resets and a later session flush keep the original image identity.
#[derive(Clone, Debug)]
pub(crate) struct MediaPaths {
    pub battery: PathBuf,
    pub states: PathBuf,
    pub profile: PathBuf,
    pub cheats: PathBuf,
}

impl MediaPaths {
    pub fn new(config: &Config, save_dir: &Path, rom: &Path, filename: &OsStr) -> Self {
        let base = save_dir.parent().unwrap_or(save_dir);
        let destination = |kind: DataDirectory| {
            kind.resolve(config, base)
                .unwrap_or_else(|| save_dir.to_path_buf())
                .join(filename)
        };
        Self {
            battery: destination(DataDirectory::Battery),
            states: destination(DataDirectory::States),
            profile: destination(DataDirectory::Profiles).with_extension("settings.json"),
            cheats: DataDirectory::Cheats.resolve(config, base).map_or_else(
                || {
                    let mut legacy = rom.as_os_str().to_owned();
                    legacy.push(".cht");
                    legacy.into()
                },
                |folder| folder.join(filename).with_extension("cht"),
            ),
        }
    }
}
