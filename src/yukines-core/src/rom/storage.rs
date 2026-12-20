//! Storage sidecars for cartridges and expansion devices.

use super::CartData;
use crate::error::EmuResult;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

impl CartData {
    /// A read-only stream beside the image. Large media stay off the heap.
    pub(crate) fn open_binary_sidecar(&self) -> io::Result<Option<fs::File>> {
        let path = self.storage_path("bin");
        if self.rom_path.is_empty() || path == Path::new(&self.rom_path) {
            return Ok(None);
        }
        match fs::symlink_metadata(&path) {
            Ok(meta) if meta.is_file() => fs::File::open(path).map(Some),
            Ok(_) => Ok(None),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub(crate) fn storage_path(&self, extension: &str) -> PathBuf {
        if extension.ends_with("sav") {
            if let Some(path) = &self.save_path {
                return path.with_extension(extension);
            }
        }
        Path::new(&self.rom_path).with_extension(extension)
    }

    /// Only a missing file permits fallback. Never mask a read error with stale data.
    pub(crate) fn read_storage(&self, extension: &str) -> io::Result<Option<Vec<u8>>> {
        let path = self.storage_path(extension);
        let bytes = read_optional(&path)?;
        if bytes.is_none() && self.save_path.is_some() {
            let legacy = Path::new(&self.rom_path).with_extension(extension);
            if legacy != path {
                return read_optional(&legacy);
            }
        }
        Ok(bytes)
    }

    pub(crate) fn write_storage(&self, path: &Path, bytes: &[u8]) -> EmuResult<()> {
        if path == Path::new(&self.rom_path) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Storage sidecar would replace the ROM.",
            )
            .into());
        }
        write_sidecar(path, bytes).map_err(|error| {
            io::Error::new(error.kind(), format!("{}: {error}", path.display())).into()
        })
    }
}

fn read_optional(path: &Path) -> io::Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(data) => Ok(Some(data)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(io::Error::new(error.kind(), format!("{}: {error}", path.display()))),
    }
}

fn write_sidecar(path: &Path, data: &[u8]) -> io::Result<()> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let temp = path.with_file_name(format!(
        ".yukines.{}.{}.tmp",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)?;
    let result = (|| {
        file.write_all(data)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}
