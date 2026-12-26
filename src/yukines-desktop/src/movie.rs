//! Movies record resolved input at the real frame boundary. YMV starts at
//! an embedded machine state. Text FM2 starts at power-on.
use crate::{config::atomic_write, i18n::{t, tf}};
use std::{
    fmt::Write,
    io::{BufRead, BufReader, Cursor, Read, Write as _},
    path::{Path, PathBuf},
};
use yukines_bridge::movie::{Header, MovieError, Ymv, MAGIC, MAX_FILE};
pub use yukines_bridge::movie::{Inputs, Sample};
use yukines_bridge::{FrameInput, HostSession, MediaKind, PortDevice};
use zip::{write::SimpleFileOptions, CompressionMethod, ZipArchive, ZipWriter};

fn invalid() -> String {
    t("movie.invalid")
}

fn fm2_name(name: &str) -> bool {
    Path::new(name)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("fm2"))
}

fn pack_fm2(path: &Path, bytes: &[u8]) -> Result<Vec<u8>, String> {
    let mut name = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("movie")
        .replace(['\\', ':'], "_");
    if !fm2_name(&name) {
        name.push_str(".fm2");
    }
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    zip.start_file(name, options).map_err(|e| e.to_string())?;
    zip.write_all(bytes).map_err(|e| e.to_string())?;
    Ok(zip.finish().map_err(|e| e.to_string())?.into_inner())
}

fn is_zip(data: &[u8]) -> bool {
    data.starts_with(b"PK\x03\x04") || data.starts_with(b"PK\x05\x06")
}

type MovieZip<'a> = ZipArchive<Cursor<&'a [u8]>>;

fn open_fm2_zip(data: &[u8]) -> Result<(MovieZip<'_>, usize), String> {
    // The ZIP reader indexes by raw name, so duplicate names disappear from
    // len(). Compare it with the on-disk entry count before choosing a movie.
    // The 22-byte end record is followed by its variable-length comment.
    let tail = &data[data.len().saturating_sub(22 + u16::MAX as usize)..];
    let (_, end) = tail
        .windows(22)
        .rev()
        .enumerate()
        .find(|(trailing, record)| {
            record.starts_with(b"PK\x05\x06")
                && usize::from(u16::from_le_bytes([record[20], record[21]])) == *trailing
        })
        .ok_or_else(invalid)?;
    let entries = usize::from(u16::from_le_bytes([end[10], end[11]]));
    if entries > 4096 {
        return Err(invalid());
    }
    let mut zip = ZipArchive::new(Cursor::new(data)).map_err(|_| invalid())?;
    if entries != zip.len() {
        return Err(t("movie.zip_count"));
    }
    let mut selected = None;
    for index in 0..zip.len() {
        let entry = zip.by_index_raw(index).map_err(|_| invalid())?;
        if !entry.is_file() || !fm2_name(entry.name()) {
            continue;
        }
        if selected.is_some() {
            return Err(t("movie.zip_count"));
        }
        if !matches!(
            entry.compression(),
            CompressionMethod::Stored | CompressionMethod::Deflated
        ) {
            return Err(t("movie.unsupported"));
        }
        if entry.size() > MAX_FILE as u64 {
            return Err(invalid());
        }
        selected = Some(index);
    }
    Ok((zip, selected.ok_or_else(|| t("movie.zip_count"))?))
}

fn unpack_fm2(data: &[u8]) -> Result<Vec<u8>, String> {
    let (mut zip, index) = open_fm2_zip(data)?;
    let entry = zip.by_index(index).map_err(|_| invalid())?;
    let size = entry.size();
    // Read through EOF for CRC validation, but never trust a forged size.
    let mut bytes = Vec::new();
    entry
        .take(size + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| invalid())?;
    if bytes.len() as u64 != size {
        return Err(invalid());
    }
    Ok(bytes)
}

fn read_movie_bytes(reader: impl Read) -> Result<Vec<u8>, String> {
    let mut data = Vec::new();
    reader
        .take(MAX_FILE as u64 + 1)
        .read_to_end(&mut data)
        .map_err(|e| e.to_string())?;
    if data.len() > MAX_FILE {
        return Err(invalid());
    }
    Ok(data)
}

// Playback detects ZIPs by content, including movies with a non-ZIP extension.
fn existing_movie_zip(path: &Path) -> Result<Option<Vec<u8>>, String> {
    let mut reader = match std::fs::File::open(path) {
        Ok(file) => BufReader::new(file),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    if !is_zip(reader.fill_buf().map_err(|e| e.to_string())?) {
        return Ok(None);
    }
    read_movie_bytes(reader).map(Some)
}

fn update_fm2_zip(data: &[u8], bytes: &[u8]) -> Result<Vec<u8>, String> {
    let (mut source, movie_index) = open_fm2_zip(data)?;
    if source.has_overlapping_files().map_err(|_| invalid())? || bytes.len() > MAX_FILE {
        return Err(invalid());
    }
    let mut out = ZipWriter::new(Cursor::new(Vec::new()));
    out.set_raw_comment(source.comment().into())
        .map_err(|e| e.to_string())?;
    for index in 0..source.len() {
        let entry = source.by_index_raw(index).map_err(|_| invalid())?;
        // Raw copying cannot retain encryption or symbolic link semantics.
        if entry.encrypted() || entry.is_symlink() {
            return Err(t("movie.unsupported"));
        }
        if index == movie_index {
            let options = entry
                .options()
                .into_full_options()
                .with_file_comment(entry.comment());
            out.start_file(entry.name(), options)
                .map_err(|e| e.to_string())?;
            out.write_all(bytes).map_err(|e| e.to_string())?;
        } else {
            out.raw_copy_file(entry).map_err(|e| e.to_string())?;
        }
    }
    let updated = out.finish().map_err(|e| e.to_string())?.into_inner();
    if updated.len() > MAX_FILE {
        return Err(invalid());
    }
    Ok(updated)
}

pub fn localized(error: MovieError) -> String {
    match error {
        MovieError::Invalid => invalid(),
        MovieError::Mismatch => t("movie.mismatch"),
        MovieError::Unsupported => t("movie.unsupported"),
        MovieError::Empty => t("movie.empty"),
        MovieError::StateIncompatible(message) | MovieError::Runtime(message) => message,
    }
}

const BUTTONS: &[u8] = b"RLDUTSBA";
const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn checksum(md5: [u8; 16]) -> String {
    let mut out = String::from("base64:");
    for chunk in md5.chunks(3) {
        let mut bytes = [0; 4];
        bytes[1..=chunk.len()].copy_from_slice(chunk);
        let n = u32::from_be_bytes(bytes);
        for i in 0..=chunk.len() {
            out.push(ALPHABET[((n >> (18 - 6 * i)) & 63) as usize] as char);
        }
    }
    out.push_str("==");
    out
}

pub fn parse_checksum(value: &str) -> Option<[u8; 16]> {
    let encoded = value.strip_prefix("base64:")?.strip_suffix("==")?;
    if encoded.len() != 22 {
        return None;
    }
    let mut output = [0; 16];
    let mut bits = 0u16;
    let mut count = 0;
    let mut dst = output.iter_mut();
    for ch in encoded.bytes() {
        bits = (bits << 6) | ALPHABET.iter().position(|&v| v == ch)? as u16;
        count += 6;
        if count >= 8 {
            count -= 8;
            *dst.next()? = (bits >> count) as u8;
        }
    }
    (bits & 15 == 0).then_some(output)
}

pub fn md5_text(md5: Option<[u8; 16]>) -> String {
    md5.map(|md5| {
        let mut out = String::with_capacity(32);
        for byte in md5 {
            use std::fmt::Write as _;
            let _ = write!(out, "{byte:02X}");
        }
        out
    })
    .unwrap_or_else(|| "-".to_string())
}

fn base64_encode(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let mut bytes = [0u8; 3];
        bytes[..chunk.len()].copy_from_slice(chunk);
        let n = u32::from_be_bytes([0, bytes[0], bytes[1], bytes[2]]);
        out.push(ALPHABET[((n >> 18) & 63) as usize] as char);
        out.push(ALPHABET[((n >> 12) & 63) as usize] as char);
        if chunk.len() > 1 {
            out.push(ALPHABET[((n >> 6) & 63) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(ALPHABET[(n & 63) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

fn base64_decode(text: &str) -> Option<Vec<u8>> {
    let mut values = Vec::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_whitespace() {
            continue;
        }
        if byte == b'=' {
            break;
        }
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        values.push(u32::from(value));
    }
    if values.len() % 4 == 1 {
        return None;
    }
    let mut out = Vec::with_capacity(values.len() * 3 / 4);
    for chunk in values.chunks(4) {
        let mut bits = 0u32;
        for (index, &value) in chunk.iter().enumerate() {
            bits |= value << (18 - 6 * index);
        }
        out.push((bits >> 16) as u8);
        if chunk.len() > 2 {
            out.push((bits >> 8) as u8);
        }
        if chunk.len() > 3 {
            out.push(bits as u8);
        }
    }
    Some(out)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum MovieSource {
    #[default]
    PowerOn,
    SoftReset,
    Savestate,
    SaveRam,
}

impl MovieSource {
    pub fn label(self) -> String {
        t(match self {
            Self::PowerOn => "movie.source.power_on",
            Self::SoftReset => "movie.source.soft_reset",
            Self::Savestate => "movie.source.savestate",
            Self::SaveRam => "movie.source.save_ram",
        })
    }
}

/// Live movie information for the FCEUX-style Playback / Recording windows.
#[derive(Debug, Clone)]
pub struct MovieInfo {
    pub path: PathBuf,
    pub format: &'static str,
    pub frames: usize,
    pub index: usize,
    pub record: bool,
    pub read_only: bool,
    pub rerecord_count: u32,
    pub source: MovieSource,
    pub rom_name: String,
    pub rom_checksum: Option<[u8; 16]>,
    pub emulator: String,
    pub pal: bool,
    pub author: String,
    pub comment: String,
}

impl MovieInfo {
    pub fn mode_label(&self) -> String {
        match (self.record, self.read_only) {
            (true, false) => t("movie.mode.record_read_write"),
            (true, true) => t("movie.mode.record_read_only"),
            (false, true) => t("movie.mode.play_read_only"),
            (false, false) => t("movie.mode.play_read_write"),
        }
    }

    fn checksum_text(&self) -> String {
        md5_text(self.rom_checksum)
    }

    pub fn length_text(&self) -> String {
        let fps = if self.pal { 50.006978 } else { 60.098814 };
        let hundredths = (self.frames as f64 * 100.0 / fps).round() as u64;
        format!(
            "{:02}:{:02}:{:02}.{:02}",
            hundredths / 360000,
            (hundredths / 6000) % 60,
            (hundredths / 100) % 60,
            hundredths % 100
        )
    }

    /// Formatted body shown in the playback / recording window.
    pub fn summary(&self) -> String {
        let file = self
            .path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let total = self.frames.to_string();
        let position = self.index.min(self.frames).to_string();
        let rerecords = self.rerecord_count.to_string();
        let mut lines = vec![
            tf("movie.window.info_file", &[("file", &file)]),
            tf(
                "movie.window.info_path",
                &[("path", &self.path.to_string_lossy())],
            ),
            tf("movie.window.info_format", &[("format", self.format)]),
            tf("movie.window.info_length", &[("length", &self.length_text())]),
            tf("movie.window.info_frames", &[("frames", &total)]),
            tf(
                "movie.window.info_position",
                &[("frame", &position), ("total", &total)],
            ),
            tf(
                "movie.window.info_rerecords",
                &[("count", &rerecords)],
            ),
            tf(
                "movie.window.info_source",
                &[("source", &self.source.label())],
            ),
            tf(
                "movie.window.info_rom",
                &[(
                    "rom",
                    if self.rom_name.is_empty() {
                        "-"
                    } else {
                        &self.rom_name
                    },
                )],
            ),
            tf(
                "movie.window.info_checksum",
                &[("checksum", &self.checksum_text())],
            ),
            tf(
                "movie.window.info_emulator",
                &[(
                    "emulator",
                    if self.emulator.is_empty() {
                        "-"
                    } else {
                        &self.emulator
                    },
                )],
            ),
            tf(
                "movie.window.info_pal",
                &[("pal", if self.pal { "On" } else { "Off" })],
            ),
        ];
        if !self.author.is_empty() {
            lines.push(tf("movie.window.info_author", &[("author", &self.author)]));
        }
        if !self.comment.is_empty() {
            lines.push(tf(
                "movie.window.info_comment",
                &[("comment", &self.comment)],
            ));
        }
        lines.push(tf(
            "movie.window.info_mode",
            &[("mode", &self.mode_label())],
        ));
        lines.push(String::new());
        lines.push(t(if self.read_only {
            "movie.window.hint_read_only"
        } else {
            "movie.window.hint_read_write"
        }));
        lines.join("\n")
    }
}

/// Movie metadata plus the current ROM identity shown in the Play Movie dialog.
#[derive(Debug, Clone)]
pub struct MoviePreview {
    pub info: MovieInfo,
    pub current_rom_checksum: Option<[u8; 16]>,
    pub new_ppu: bool,
}

/// Record dialog payload.
#[derive(Debug, Clone)]
pub struct RecordRequest {
    pub path: PathBuf,
    pub fm2: bool,
    pub source: MovieSource,
    pub author: String,
}

/// Play Movie dialog payload.
#[derive(Debug, Clone)]
pub struct PlayRequest {
    pub path: PathBuf,
    pub read_only: bool,
    pub stop_frame: Option<usize>,
}

/// Unified movie start request used by the desktop dialogs.
#[derive(Debug, Clone)]
pub struct MovieStartOptions {
    pub record: bool,
    pub fm2: bool,
    pub source: MovieSource,
    pub read_only: bool,
    pub stop_frame: Option<usize>,
    pub author: String,
}

pub struct Movie {
    initial: Vec<u8>,
    saveram: Vec<u8>,
    fm2: bool,
    header: Header,
    md5: Option<[u8; 16]>,
    unverified: bool,
    name: String,
    pub frames: Inputs,
    pub rerecord_count: u32,
    pub source: MovieSource,
    pub rom_name: String,
    pub emulator: String,
    pub pal: bool,
    pub author: String,
    pub comment: String,
}

impl Movie {
    pub fn new(host: &HostSession, fm2: bool) -> Result<Self, String> {
        let movie = Self::from_host(host, fm2)?;
        if fm2 && movie.md5.is_none() {
            return Err(t("movie.unsupported"));
        }
        Ok(movie)
    }

    pub fn create_recording(
        host: &mut HostSession,
        fm2: bool,
        source: MovieSource,
    ) -> Result<Self, String> {
        let mut movie = Self::from_host(host, fm2)?;
        movie.source = source;
        match source {
            MovieSource::PowerOn => {
                if !fm2 {
                    host.reset().map_err(|e| e.to_string())?;
                    movie.initial = host.save_replay().map_err(|e| e.to_string())?;
                }
            }
            MovieSource::SaveRam => {
                let sram = host.export_battery_bytes().map_err(|e| e.to_string())?;
                if fm2 {
                    movie.saveram = sram;
                    movie.initial.clear();
                } else {
                    host.reset().map_err(|e| e.to_string())?;
                    if !sram.is_empty() {
                        host.import_battery_bytes(&sram).map_err(|e| e.to_string())?;
                    }
                    movie.initial = host.save_replay().map_err(|e| e.to_string())?;
                }
            }
            MovieSource::Savestate | MovieSource::SoftReset => {
                if fm2 {
                    movie.initial = host.save_replay().map_err(|e| e.to_string())?;
                }
            }
        }
        Ok(movie)
    }

    fn from_host(host: &HostSession, fm2: bool) -> Result<Self, String> {
        let cart = host.cart_info().ok_or_else(invalid)?;
        if fm2
            && (host.media_kind() != MediaKind::Cartridge
                || host.controller_mode().has_four_players()
                || [
                    host.boot_config().port1_device,
                    host.boot_config().port2_device,
                ]
                .iter()
                .any(|p| !matches!(p, PortDevice::StandardPad | PortDevice::NesController))
                || host.expansion_device().is_some()
                || host.has_mouse()
                || host.has_keyboard()
                || host.is_vs_system()
                || host.has_dual_pointers()
                || host.snes_ports() != [false; 2]
                || cart.machine_kind == yukines_bridge::Machine::Dendy)
        {
            return Err(t("movie.unsupported"));
        }
        // Text FM2 has no field for a randomized power-on state.
        if fm2
            && (host.boot_config().initial_ram_mode == 2
                || host.boot_config().power_up_alignment != 0)
        {
            return Err(t("movie.power"));
        }
        let name = Path::new(&cart.rom_path)
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .replace(['\n', '\r'], " ");
        let header = Header::from_host(host).map_err(localized)?;
        let rom_path = Path::new(&cart.rom_path);
        let rom_name = if cart.rom_path.is_empty() {
            name.clone()
        } else {
            rom_path
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        };
        Ok(Self {
            initial: if fm2 {
                Vec::new()
            } else {
                host.save_replay().map_err(|e| e.to_string())?
            },
            saveram: Vec::new(),
            fm2,
            header,
            md5: cart.fm2_rom_md5,
            unverified: false,
            name,
            frames: Inputs::default(),
            rerecord_count: 0,
            source: if fm2 {
                MovieSource::PowerOn
            } else {
                MovieSource::Savestate
            },
            rom_name,
            emulator: format!("YukiNES {}", env!("CARGO_PKG_VERSION")),
            pal: header.region == 1,
            author: String::new(),
            comment: String::new(),
        })
    }

    pub fn unverified(&self) -> bool {
        self.unverified
    }

    pub fn warning(&self) -> Option<String> {
        self.unverified().then(|| t("movie.unverified"))
    }

    pub fn is_fm2(&self) -> bool {
        self.fm2
    }

    pub fn format(&self) -> &'static str {
        if self.is_fm2() {
            "FM2"
        } else {
            "YMV"
        }
    }

    pub fn increment_rerecord(&mut self) {
        self.rerecord_count = self.rerecord_count.saturating_add(1);
    }

    pub fn rom_checksum(&self) -> Option<[u8; 16]> {
        self.md5
    }

    pub fn checksum_text(&self) -> String {
        md5_text(self.md5).trim_end_matches('-').to_string()
    }

    pub fn start(&self, host: &mut HostSession) -> Result<(), String> {
        if Header::from_host(host).map_err(localized)? != self.header {
            return Err(t("movie.mismatch"));
        }
        if self.fm2 {
            if self.md5 != host.cart_info().and_then(|cart| cart.fm2_rom_md5) {
                return Err(t("movie.mismatch"));
            }
            host.reset().map_err(|e| e.to_string())?;
            if !self.initial.is_empty() {
                host.load_replay(&self.initial).map_err(|e| e.to_string())?;
            } else if !self.saveram.is_empty() {
                host.import_battery_bytes(&self.saveram)
                    .map_err(|e| e.to_string())?;
            }
            return Ok(());
        }
        host.load_replay(&self.initial).map_err(|e| e.to_string())
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        if self.frames.is_empty() {
            return Err(t("movie.empty"));
        }
        let mut bytes = self.encode()?;
        if self.is_fm2() {
            if let Some(archive) = existing_movie_zip(path)? {
                bytes = update_fm2_zip(&archive, &bytes)?;
            } else if path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("zip"))
            {
                bytes = pack_fm2(path, &bytes)?;
            }
        }
        atomic_write(path, &bytes).map_err(|e| e.to_string())
    }

    pub fn encode(&self) -> Result<Vec<u8>, String> {
        if self.is_fm2() {
            let mut out = format!(
                "version 3\nemuVersion 0\nrerecordCount {}\npalFlag {}\nromFilename {}\n\
                 romChecksum {}\ncomment YukiNES CRC32 {:08X}\nfourscore 0\nport0 1\nport1 1\nport2 0\nbinary 0\n",
                self.rerecord_count,
                self.header.region,
                if self.rom_name.is_empty() { &self.name } else { &self.rom_name },
                checksum(self.md5.ok_or_else(|| t("movie.unsupported"))?),
                self.header.crc
            );
            if !self.author.is_empty() {
                out.push_str(&format!("author {}\n", self.author));
            }
            if !self.initial.is_empty() {
                out.push_str(&format!("savestate {}\n", base64_encode(&self.initial)));
            }
            if !self.saveram.is_empty() {
                out.push_str(&format!("saveram {}\n", base64_encode(&self.saveram)));
            }
            for i in 0..self.frames.len() {
                let sample = self.frames.at(i).ok_or_else(invalid)?;
                write!(out, "|{}|", sample.command).unwrap();
                for buttons in &sample.input.pad[..2] {
                    for (bit, &letter) in BUTTONS.iter().enumerate() {
                        out.push(if buttons & (128 >> bit) != 0 {
                            letter as char
                        } else {
                            '.'
                        });
                    }
                    out.push('|');
                }
                out.push_str("|\n");
            }
            return Ok(out.into_bytes());
        }
        Ok(Ymv::encode_parts(self.header, &self.initial, &self.frames))
    }

    pub fn read(host: &HostSession, path: &Path) -> Result<Self, String> {
        let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
        Self::decode(host, &read_movie_bytes(file)?)
    }

    pub fn decode(host: &HostSession, data: &[u8]) -> Result<Self, String> {
        if data.len() > MAX_FILE {
            return Err(invalid());
        }
        if data.starts_with(MAGIC) {
            let ymv = Ymv::decode(data).map_err(localized)?;
            if ymv.header != Header::from_host(host).map_err(localized)? {
                return Err(t("movie.mismatch"));
            }
            return Ok(Self {
                header: ymv.header,
                initial: ymv.initial,
                saveram: Vec::new(),
                fm2: false,
                frames: ymv.frames,
                name: String::new(),
                md5: None,
                unverified: false,
                rerecord_count: 0,
                source: MovieSource::Savestate,
                rom_name: String::new(),
                emulator: format!("YukiNES {}", env!("CARGO_PKG_VERSION")),
                pal: ymv.header.region == 1,
                author: String::new(),
                comment: String::new(),
            });
        }
        // ZIP entries must be text FM2. Do not recursively open nested archives.
        let unpacked;
        let data = if is_zip(data) {
            unpacked = unpack_fm2(data)?;
            unpacked.as_slice()
        } else {
            data
        };
        let mut movie = Self::from_host(host, true)?;
        movie.parse_fm2(std::str::from_utf8(data).map_err(|_| invalid())?)?;
        if movie.frames.is_empty() {
            return Err(t("movie.empty"));
        }
        Ok(movie)
    }

    fn parse_fm2(&mut self, text: &str) -> Result<(), String> {
        self.unverified = true;
        let mut version = false;
        let mut pal = 0;
        let mut ports = [true, true];
        let mut has_savestate = false;
        let mut has_saveram = false;
        for line in text
            .trim_start_matches('\u{feff}')
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
        {
            if let Some(row) = line.strip_prefix('|') {
                let mut fields = row.split('|');
                let command = fields
                    .next()
                    .and_then(|v| v.parse::<u8>().ok())
                    .ok_or_else(invalid)?;
                if command > 2 {
                    return Err(t("movie.unsupported"));
                }
                let mut input = FrameInput::default();
                for (i, &enabled) in ports.iter().enumerate() {
                    let pad = fields.next().ok_or_else(invalid)?;
                    if !enabled && pad.is_empty() {
                        continue;
                    }
                    if pad.len() != 8 {
                        return Err(invalid());
                    }
                    for (bit, ch) in pad.bytes().enumerate() {
                        if ch == b'.' || ch == b' ' {
                            continue;
                        }
                        if !ch.is_ascii_graphic() || !enabled {
                            return Err(invalid());
                        }
                        input.pad[i] |= 128 >> bit;
                    }
                }
                if !row.ends_with('|') || fields.any(|v| !v.is_empty()) {
                    return Err(invalid());
                }
                self.frames.push(Sample { command, input });
                continue;
            }
            if !self.frames.is_empty() {
                return Err(invalid());
            }
            let (key, value) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
            let value = value.trim();
            match key {
                "version" => version = value == "3",
                "palFlag" => pal = value.parse().map_err(|_| invalid())?,
                "port0" | "port1" if matches!(value, "0" | "1") => {
                    ports[usize::from(key == "port1")] = value == "1"
                }
                "binary" | "fourscore" | "port2" | "FDS" | "NewPPU" if value == "0" => {}
                "savestate" => {
                    let bytes = base64_decode(value).ok_or_else(|| t("movie.unsupported"))?;
                    self.initial = bytes;
                    has_savestate = true;
                }
                "saveram" => {
                    let bytes = base64_decode(value).ok_or_else(|| t("movie.unsupported"))?;
                    self.saveram = bytes;
                    has_saveram = true;
                }
                "binary" | "fourscore" | "port0" | "port1" | "port2" | "FDS" => {
                    return Err(t("movie.unsupported"))
                }
                "romChecksum" => {
                    let hash = parse_checksum(value).ok_or_else(|| t("movie.checksum_invalid"))?;
                    if Some(hash) != self.md5 {
                        return Err(t("movie.mismatch"));
                    }
                    self.unverified = false;
                }
                "rerecordCount" => {
                    self.rerecord_count = value.parse().map_err(|_| invalid())?;
                }
                "romFilename" => self.rom_name = value.to_string(),
                "author" => self.author = value.to_string(),
                "emuVersion" => {
                    let version: u32 = value.parse().map_err(|_| invalid())?;
                    self.emulator = if version == 0 {
                        format!("YukiNES {}", env!("CARGO_PKG_VERSION"))
                    } else if version < 20000 {
                        format!("FCEU {}.{:02}.{:02}", version / 10000, (version / 100) % 100, version % 100)
                    } else {
                        format!("FCEUX {}.{:02}.{:02}", version / 10000, (version / 100) % 100, version % 100)
                    };
                }
                "comment" if value.starts_with("YukiNES CRC32 ") => {
                    if value != format!("YukiNES CRC32 {:08X}", self.header.crc) {
                        return Err(t("movie.mismatch"));
                    }
                    self.unverified = false;
                }
                "comment" => self.comment = value.to_string(),
                _ if value.is_empty() && key != "romFilename" => return Err(invalid()),
                _ => {}
            }
        }
        if !version {
            return Err(invalid());
        }
        if pal != self.header.region {
            return Err(t("movie.mismatch"));
        }
        self.pal = pal == 1;
        self.source = if has_savestate && !self.initial.is_empty() {
            MovieSource::Savestate
        } else if has_saveram && !self.saveram.is_empty() {
            MovieSource::SaveRam
        } else {
            MovieSource::PowerOn
        };
        Ok(())
    }
}
