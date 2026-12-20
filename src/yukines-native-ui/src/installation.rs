//! Keep signed macOS resources immutable. Unbundled builds, including the
//! portable Windows executables, keep their original beside-executable layout.
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Installation {
    pub resources: PathBuf,
    pub data: PathBuf,
}

impl Installation {
    pub fn current() -> Result<Self, String> {
        let exe = std::env::current_exe().map_err(|error| error.to_string())?;
        Self::for_executable(&exe, std::env::var_os("HOME").as_deref().map(Path::new))
    }

    pub fn for_executable(exe: &Path, home: Option<&Path>) -> Result<Self, String> {
        let dir = exe.parent().ok_or("Executable has no parent directory")?;
        #[cfg(target_os = "macos")]
        if let Some(contents) = dir.parent().filter(|contents| {
            dir.ends_with("Contents/MacOS")
                && contents
                    .parent()
                    .and_then(Path::extension)
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("app"))
        }) {
            let user = home
                .filter(|path| path.is_absolute())
                .ok_or("No home directory for YukiNES application data")?;
            return Ok(Self {
                resources: contents.join("Resources"),
                data: user.join("Library/Application Support/YukiNES"),
            });
        }
        #[cfg(not(target_os = "macos"))]
        let _ = home;
        Ok(Self {
            resources: dir.to_owned(),
            data: dir.to_owned(),
        })
    }

    /// Keep existing per-user BIOS locations when running a portable build.
    pub fn bios_directory(&self) -> PathBuf {
        #[cfg(windows)]
        if let Some(root) = std::env::var_os("APPDATA").filter(|path| !path.is_empty()) {
            return PathBuf::from(root).join("YukiNES");
        }
        self.data.clone()
    }

    /// Extra search directory for assets installed by the user. The portable
    /// layout already searches this location as its main resource directory.
    pub fn extra(&self, folder: &str) -> Option<PathBuf> {
        (self.data != self.resources).then(|| self.data.join(folder))
    }
}
