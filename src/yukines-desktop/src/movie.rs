//! Movies record resolved input at the real frame boundary. YMV starts at
//! an embedded machine state. Text FM2 starts at power-on.
use crate::{config::atomic_write, i18n::t};
use std::{
    fmt::Write,
    io::{Cursor, Read, Write as _},
    path::Path,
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

fn unpack_fm2(data: &[u8]) -> Result<Vec<u8>, String> {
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
        selected = Some((index, entry.size()));
    }
    let (index, size) = selected.ok_or_else(|| t("movie.zip_count"))?;
    if size > MAX_FILE as u64 {
        return Err(invalid());
    }
    // Read through EOF for CRC validation, but never trust a forged size.
    let mut bytes = Vec::new();
    zip.by_index(index)
        .map_err(|_| invalid())?
        .take(size + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| invalid())?;
    if bytes.len() as u64 != size {
        return Err(invalid());
    }
    Ok(bytes)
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

pub struct Movie {
    initial: Vec<u8>,
    header: Header,
    md5: Option<[u8; 16]>,
    unverified: bool,
    name: String,
    pub frames: Inputs,
}

impl Movie {
    pub fn new(host: &HostSession, fm2: bool) -> Result<Self, String> {
        let movie = Self::from_host(host, fm2)?;
        if fm2 && movie.md5.is_none() {
            return Err(t("movie.unsupported"));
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
        Ok(Self {
            initial: if fm2 {
                Vec::new()
            } else {
                host.save_replay().map_err(|e| e.to_string())?
            },
            header: Header::from_host(host).map_err(localized)?,
            md5: cart.fm2_rom_md5,
            unverified: false,
            name,
            frames: Inputs::default(),
        })
    }

    pub fn unverified(&self) -> bool {
        self.unverified
    }

    pub fn warning(&self) -> Option<String> {
        self.unverified().then(|| t("movie.unverified"))
    }

    pub fn is_fm2(&self) -> bool {
        self.initial.is_empty()
    }

    pub fn start(&self, host: &mut HostSession) -> Result<(), String> {
        if Header::from_host(host).map_err(localized)? != self.header {
            return Err(t("movie.mismatch"));
        }
        if self.is_fm2() {
            if self.md5 != host.cart_info().and_then(|cart| cart.fm2_rom_md5) {
                return Err(t("movie.mismatch"));
            }
            return host.reset().map_err(|e| e.to_string());
        }
        host.load_replay(&self.initial).map_err(|e| e.to_string())
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        if self.frames.is_empty() {
            return Err(t("movie.empty"));
        }
        let mut bytes = self.encode()?;
        if self.is_fm2()
            && path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("zip"))
        {
            bytes = pack_fm2(path, &bytes)?;
        }
        atomic_write(path, &bytes).map_err(|e| e.to_string())
    }

    pub fn encode(&self) -> Result<Vec<u8>, String> {
        if self.is_fm2() {
            let mut out = format!(
                "version 3\nemuVersion 0\nrerecordCount 0\npalFlag {}\nromFilename {}\n\
                 romChecksum {}\ncomment YukiNES CRC32 {:08X}\nfourscore 0\nport0 1\nport1 1\nport2 0\nbinary 0\n",
                self.header.region, self.name, checksum(self.md5.ok_or_else(|| t("movie.unsupported"))?), self.header.crc
            );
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
        let mut data = Vec::new();
        std::fs::File::open(path)
            .and_then(|file| file.take(MAX_FILE as u64 + 1).read_to_end(&mut data))
            .map_err(|e| e.to_string())?;
        Self::decode(host, &data)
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
                frames: ymv.frames,
                name: String::new(),
                md5: None,
                unverified: false,
            });
        }
        // ZIP entries must be text FM2. Do not recursively open nested archives.
        let unpacked;
        let data = if data.starts_with(b"PK\x03\x04") || data.starts_with(b"PK\x05\x06") {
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
                "binary" | "fourscore" | "port0" | "port1" | "port2" | "savestate" | "FDS"
                | "saveram" => return Err(t("movie.unsupported")),
                "romChecksum" => {
                    let hash = parse_checksum(value).ok_or_else(|| t("movie.checksum_invalid"))?;
                    if Some(hash) != self.md5 {
                        return Err(t("movie.mismatch"));
                    }
                    self.unverified = false;
                }
                "comment" if value.starts_with("YukiNES CRC32 ") => {
                    if value != format!("YukiNES CRC32 {:08X}", self.header.crc) {
                        return Err(t("movie.mismatch"));
                    }
                    self.unverified = false;
                }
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
        Ok(())
    }
}
