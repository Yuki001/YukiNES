//! Shared executor for the declarative NES 2.0 mapper cases in
//! `cases/*.json`.
//!
//! The JSON format, the synthetic ROM layout and every step operator are
//! defined by `docs/nes2-mappers/test-spec-format.md`; the C implementation in
//! Synthetic ROM builder and step-assertion runner for declarative mapper cases.
//! this module reproduces **byte for byte**:
//!
//! * the same header fields (`tag1k` page tags, NES 2.0 exponent sizing,
//! RAM nibbles, `misc_rom_kb`, `patches`, `dip`), so a case that passes on
//! Synthetic ROM bytes must be deterministic across runs;
//! * the same step semantics, including `open_bus`, `expect_mirror`, `set_dip`,
//! `set_pad` (player-1 controller bitmask) and `soft_reset`;
//! * an extra save-state round trip at the end of every case (the C runner has
//! No save states), which also guards the new boards' `save_state` /
//! `load_state` implementations.
//!
//! Everything is dependency free: the crate deliberately keeps its dependency
//! list unchanged so `--locked` builds keep working.

use std::path::{Path, PathBuf};

use yukines_core::mappers::PpuBusCtx;
use yukines_core::ppu::Mirroring;
use yukines_core::Emulator;

// ---------------------------------------------------------------------------
// Minimal JSON reader
// ---------------------------------------------------------------------------

/// Parsed JSON value (objects keep their key order for stable diffs).
#[derive(Clone, Debug, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    Array(Vec<Json>),
    Object(Vec<(String, Json)>),
}

impl Json {
    /// Object member lookup.
    pub fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Object(entries) => entries
                .iter()
                .find(|(name, _)| name == key)
                .map(|(_, value)| value),
            _ => None,
        }
    }

    /// String payload.
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Json::Str(text) => Some(text),
            _ => None,
        }
    }

    /// Boolean payload.
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Json::Bool(value) => Some(*value),
            _ => None,
        }
    }

    /// Array payload.
    pub fn as_array(&self) -> Option<&[Json]> {
        match self {
            Json::Array(items) => Some(items),
            _ => None,
        }
    }

    /// Integer payload, accepting `1.0`-style floats.
    pub fn as_i64(&self) -> Option<i64> {
        match *self {
            Json::Int(value) => Some(value),
            Json::Float(value) if value.fract() == 0.0 => Some(value as i64),
            _ => None,
        }
    }

    /// Address/value field: a JSON integer or a `"0x.."` / decimal string.
    pub fn as_number(&self) -> Option<i64> {
        match self {
            Json::Int(value) => Some(*value),
            Json::Float(value) => Some(*value as i64),
            Json::Str(text) => {
                let text = text.trim();
                if let Some(hex) = text
                    .strip_prefix("0x")
                    .or_else(|| text.strip_prefix("0X"))
                {
                    i64::from_str_radix(hex, 16).ok()
                } else {
                    text.parse::<i64>().ok()
                }
            }
            _ => None,
        }
    }
}

/// Parses a complete JSON document.
pub fn parse_json(text: &str) -> Result<Json, String> {
    let bytes = text.as_bytes();
    let mut cursor = 0usize;
    let value = parse_value(bytes, &mut cursor)?;
    skip_ws(bytes, &mut cursor);
    if cursor != bytes.len() {
        return Err(format!("trailing characters at byte {cursor}"));
    }
    Ok(value)
}

fn skip_ws(bytes: &[u8], cursor: &mut usize) {
    while *cursor < bytes.len() && matches!(bytes[*cursor], b' ' | b'\t' | b'\n' | b'\r') {
        *cursor += 1;
    }
}

fn expect(bytes: &[u8], cursor: &mut usize, byte: u8) -> Result<(), String> {
    if bytes.get(*cursor) == Some(&byte) {
        *cursor += 1;
        Ok(())
    } else {
        Err(format!(
            "expected '{}' at byte {}",
            byte as char,
            *cursor
        ))
    }
}

fn parse_value(bytes: &[u8], cursor: &mut usize) -> Result<Json, String> {
    skip_ws(bytes, cursor);
    match bytes.get(*cursor).copied() {
        None => Err("unexpected end of JSON".to_string()),
        Some(b'{') => {
            *cursor += 1;
            let mut entries = Vec::new();
            skip_ws(bytes, cursor);
            if bytes.get(*cursor) == Some(&b'}') {
                *cursor += 1;
                return Ok(Json::Object(entries));
            }
            loop {
                skip_ws(bytes, cursor);
                let key = match parse_value(bytes, cursor)? {
                    Json::Str(key) => key,
                    _ => return Err(format!("object key must be a string at byte {}", *cursor)),
                };
                skip_ws(bytes, cursor);
                expect(bytes, cursor, b':')?;
                let value = parse_value(bytes, cursor)?;
                entries.push((key, value));
                skip_ws(bytes, cursor);
                match bytes.get(*cursor) {
                    Some(b',') => *cursor += 1,
                    Some(b'}') => {
                        *cursor += 1;
                        return Ok(Json::Object(entries));
                    }
                    _ => return Err(format!("expected ',' or '}}' at byte {}", *cursor)),
                }
            }
        }
        Some(b'[') => {
            *cursor += 1;
            let mut items = Vec::new();
            skip_ws(bytes, cursor);
            if bytes.get(*cursor) == Some(&b']') {
                *cursor += 1;
                return Ok(Json::Array(items));
            }
            loop {
                items.push(parse_value(bytes, cursor)?);
                skip_ws(bytes, cursor);
                match bytes.get(*cursor) {
                    Some(b',') => *cursor += 1,
                    Some(b']') => {
                        *cursor += 1;
                        return Ok(Json::Array(items));
                    }
                    _ => return Err(format!("expected ',' or ']' at byte {}", *cursor)),
                }
            }
        }
        Some(b'"') => {
            *cursor += 1;
            let mut out = String::new();
            loop {
                let byte = *bytes
                    .get(*cursor)
                    .ok_or_else(|| "unterminated string".to_string())?;
                *cursor += 1;
                match byte {
                    b'"' => return Ok(Json::Str(out)),
                    b'\\' => {
                        let escape = *bytes
                            .get(*cursor)
                            .ok_or_else(|| "unterminated escape".to_string())?;
                        *cursor += 1;
                        match escape {
                            b'"' => out.push('"'),
                            b'\\' => out.push('\\'),
                            b'/' => out.push('/'),
                            b'b' => out.push('\u{0008}'),
                            b'f' => out.push('\u{000C}'),
                            b'n' => out.push('\n'),
                            b'r' => out.push('\r'),
                            b't' => out.push('\t'),
                            b'u' => {
                                let hex = bytes
                                    .get(*cursor..*cursor + 4)
                                    .ok_or_else(|| "truncated \\u escape".to_string())?;
                                let hex = std::str::from_utf8(hex)
                                    .map_err(|_| "invalid \\u escape".to_string())?;
                                let code = u32::from_str_radix(hex, 16)
                                    .map_err(|_| "invalid \\u escape".to_string())?;
                                *cursor += 4;
                                out.push(char::from_u32(code).unwrap_or('\u{FFFD}'));
                            }
                            _ => return Err(format!("unknown escape at byte {}", *cursor)),
                        }
                    }
                    _ => out.push(byte as char),
                }
            }
        }
        Some(b't') => {
            *cursor += 4;
            Ok(Json::Bool(true))
        }
        Some(b'f') => {
            *cursor += 5;
            Ok(Json::Bool(false))
        }
        Some(b'n') => {
            *cursor += 4;
            Ok(Json::Null)
        }
        Some(_) => parse_number(bytes, cursor),
    }
}

fn parse_number(bytes: &[u8], cursor: &mut usize) -> Result<Json, String> {
    let start = *cursor;
    if bytes.get(*cursor) == Some(&b'-') {
        *cursor += 1;
    }
    while matches!(bytes.get(*cursor), Some(b'0'..=b'9')) {
        *cursor += 1;
    }
    let mut integral = true;
    if bytes.get(*cursor) == Some(&b'.') {
        integral = false;
        *cursor += 1;
        while matches!(bytes.get(*cursor), Some(b'0'..=b'9')) {
            *cursor += 1;
        }
    }
    if matches!(bytes.get(*cursor), Some(b'e') | Some(b'E')) {
        integral = false;
        *cursor += 1;
        if matches!(bytes.get(*cursor), Some(b'+') | Some(b'-')) {
            *cursor += 1;
        }
        while matches!(bytes.get(*cursor), Some(b'0'..=b'9')) {
            *cursor += 1;
        }
    }
    let text = std::str::from_utf8(&bytes[start..*cursor])
        .map_err(|_| format!("invalid number at byte {start}"))?;
    if integral {
        text.parse::<i64>()
            .map(Json::Int)
            .map_err(|_| format!("invalid integer {text:?}"))
    } else {
        text.parse::<f64>()
            .map(Json::Float)
            .map_err(|_| format!("invalid number {text:?}"))
    }
}

// ---------------------------------------------------------------------------
// Case model
// ---------------------------------------------------------------------------

/// One declarative mapper case.
#[derive(Clone, Debug)]
pub struct Case {
    pub name: String,
    /// iNES/NES 2.0 mapper number (`0` for UNIF cases, which have none).
    pub mapper: u16,
    /// `rom.format == "unif"`: the case builds a UNIF container instead of an
    /// iNES/NES 2.0 header image.
    pub unif: bool,
    pub description: String,
    rom: Json,
    steps: Vec<Json>,
}

impl Case {
    /// Updates a CPU read expectation for a hardware difference from the shared runner.
    pub fn override_cpu_read(&mut self, addr: u16, value: u8) {
        for step in &mut self.steps {
            if step.get("op").and_then(Json::as_str) == Some("cpu_read")
                && step.get("addr").and_then(Json::as_number) == Some(i64::from(addr))
            {
                if let Json::Object(fields) = step {
                    let (_, expected) = fields
                        .iter_mut()
                        .find(|(key, _)| key == "expect")
                        .expect("CPU read has an expect field");
                    *expected = Json::Int(i64::from(value));
                }
            }
        }
    }
}

/// A `cases/<batch>.json` file.
#[derive(Clone, Debug)]
pub struct Batch {
    pub batch: String,
    pub cases: Vec<Case>,
}

impl Batch {
    /// Finds a case by its (`name`) field.
    pub fn case(&self, name: &str) -> Option<&Case> {
        self.cases.iter().find(|case| case.name == name)
    }

    /// Case names in file order.
    pub fn names(&self) -> Vec<&str> {
        self.cases.iter().map(|case| case.name.as_str()).collect()
    }
}

/// Directory holding the declarative mapper test case files (`rust/yukines-tests/cases`).
pub fn cases_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("cases")
}

/// Loads `cases/<file>` (e.g. `w1a.json`).
pub fn load_batch(file: &str) -> Result<Batch, String> {
    let path = cases_dir().join(file);
    load_batch_from(&path)
}

/// Loads an explicit case file path.
pub fn load_batch_from(path: &Path) -> Result<Batch, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let root = parse_json(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    let batch = root
        .get("batch")
        .and_then(Json::as_str)
        .unwrap_or("")
        .to_string();
    let cases = root
        .get("cases")
        .and_then(Json::as_array)
        .ok_or_else(|| format!("{}: expected a top-level cases array", path.display()))?;
    let mut parsed = Vec::with_capacity(cases.len());
    for case in cases {
        let name = case
            .get("name")
            .and_then(Json::as_str)
            .ok_or_else(|| format!("{}: case without a name", path.display()))?
            .to_string();
        let rom = case
            .get("rom")
            .cloned()
            .ok_or_else(|| format!("{name}: missing rom object"))?;
        let unif = rom.get("format").and_then(Json::as_str) == Some("unif");
        // UNIF cases are addressed by board name instead of a mapper number.
        let mapper = match case.get("mapper").and_then(Json::as_number) {
            Some(mapper) => mapper,
            None if unif => 0,
            None => return Err(format!("{name}: case.mapper must be an integer")),
        };
        if !(0..=4095).contains(&mapper) {
            return Err(format!("{name}: case.mapper out of range"));
        }
        let description = case
            .get("description")
            .and_then(Json::as_str)
            .unwrap_or("")
            .to_string();
        let steps = case
            .get("steps")
            .and_then(Json::as_array)
            .ok_or_else(|| format!("{name}: steps must be an array"))?
            .to_vec();
        parsed.push(Case {
            name,
            mapper: mapper as u16,
            unif,
            description,
            rom,
            steps,
        });
    }
    Ok(Batch {
        batch,
        cases: parsed,
    })
}

/// Runs one case, panicking with the case name and failing step on mismatch.
///
/// Used by the per-case `#[test]` functions so a failure names exactly one
/// mapper path.
pub fn assert_case_passes(file: &str, name: &str) {
    let batch = load_batch(file).unwrap_or_else(|e| panic!("{e}"));
    let case = batch
        .case(name)
        .unwrap_or_else(|| panic!("{file}: no case named {name}"));
    if let Err(message) = run_case(case) {
        panic!("{message}");
    }
}

// ---------------------------------------------------------------------------
// Synthetic NES 2.0 image (mirror of synthetic_rom.c)
// ---------------------------------------------------------------------------

/// One writable ROM region the `patches` field can target.
struct Region {
    name: &'static str,
    start: usize,
    len: usize,
}

fn rom_size_upper(low: &mut u8, units: u64, unit_size: u64) -> Result<u8, String> {
    if units < 0xf00 {
        *low = units as u8;
        return Ok((units >> 8) as u8);
    }
    let mut bytes = units
        .checked_mul(unit_size)
        .ok_or_else(|| "PRG/CHR ROM size overflows".to_string())?;
    let mut exponent = 0u32;
    while bytes & 1 == 0 {
        bytes >>= 1;
        exponent += 1;
    }
    if bytes > 7 || exponent > 30 {
        return Err("PRG/CHR ROM size is not representable in NES 2.0".to_string());
    }
    *low = ((exponent << 2) as u8) | (bytes >> 1) as u8;
    Ok(15)
}

fn ram_size_shift_bytes(bytes: u64) -> Result<u8, String> {
    if bytes == 0 {
        return Ok(0);
    }
    if bytes < 128 || bytes & (bytes - 1) != 0 {
        return Err(
            "NES 2.0 RAM sizes must be zero or powers of two of at least 128 bytes".to_string(),
        );
    }
    let mut shift = 0u8;
    let mut value = bytes;
    while {
        value >>= 1;
        value >= 64
    } {
        shift += 1;
    }
    Ok(shift)
}

fn ram_size_shift(kb: u64) -> Result<u8, String> {
    ram_size_shift_bytes(kb * 1024)
}

fn rom_field(rom: &Json, key: &str, fallback: u64, limit: u64) -> Result<u64, String> {
    match rom.get(key) {
        None => Ok(fallback),
        Some(value) => {
            let number = value
                .as_number()
                .ok_or_else(|| format!("rom.{key} must be an integer in 0..{limit}"))?;
            if number < 0 || number as u64 > limit {
                return Err(format!("rom.{key} must be an integer in 0..{limit}"));
            }
            Ok(number as u64)
        }
    }
}

/// Builds the deterministic image a case asks for (`nes2` header image or a
/// `unif` container).
pub fn synthesize_rom(rom: &Json) -> Result<Vec<u8>, String> {
    match rom.get("format").and_then(Json::as_str) {
        Some("unif") => return synthesize_unif(rom),
        Some("nes2") | None => {}
        Some(other) => return Err(format!("rom.format must be nes2 or unif, got {other:?}")),
    }
    synthesize_nes2(rom)
}

/// Fills one 1 KiB page's tag bytes (`fill_tags` of `synthetic_rom.c`).
fn fill_tags(data: &mut [u8], low_tag: u8, high_tag: u8, misc: bool) {
    for page in 0..data.len() / 1024 {
        let tag = page * 1024;
        data[tag] = page as u8;
        data[tag + 1] = (page >> 8) as u8;
        if misc {
            data[tag + 2] = low_tag;
            data[tag + 3] = high_tag;
        } else {
            data[tag + 2] = data[tag] ^ low_tag;
            data[tag + 3] = data[tag + 1] ^ high_tag;
        }
    }
}

/// Applies a `patches`/`chr_patches` array to one UNIF payload region.
fn apply_unif_patches(
    rom: &Json,
    field: &str,
    default_region: &str,
    prg: &mut [u8],
    chr: &mut [u8],
) -> Result<(), String> {
    let Some(patches) = rom.get(field) else {
        return Ok(());
    };
    let patches = patches
        .as_array()
        .ok_or_else(|| format!("rom.{field} must be an array"))?;
    for (number, patch) in patches.iter().enumerate() {
        let region = patch
            .get("region")
            .and_then(Json::as_str)
            .unwrap_or(default_region);
        let target: &mut [u8] = match region {
            "prg" => prg,
            "chr" => chr,
            other => {
                return Err(format!(
                    "rom {field} {} has an invalid region {other:?}",
                    number + 1
                ))
            }
        };
        let mut offset = patch
            .get("offset")
            .and_then(Json::as_number)
            .ok_or_else(|| format!("rom {field} {} has no offset", number + 1))?;
        if offset < 0 || offset as usize > target.len() {
            return Err(format!("rom {field} {} offset out of range", number + 1));
        }
        let bytes = patch
            .get("bytes")
            .and_then(Json::as_array)
            .ok_or_else(|| format!("rom {field} {} has no bytes array", number + 1))?;
        for byte in bytes {
            let value = byte
                .as_number()
                .filter(|value| (0..=255).contains(value))
                .ok_or_else(|| {
                    format!(
                        "rom {field} {} has an invalid byte at {} offset {offset}",
                        number + 1,
                        region
                    )
                })?;
            if offset as usize >= target.len() {
                return Err(format!(
                    "rom {field} {} writes past {} offset 0x{offset:X}",
                    number + 1,
                    region
                ));
            }
            target[offset as usize] = value as u8;
            offset += 1;
        }
    }
    Ok(())
}

fn write_unif_chunk(out: &mut Vec<u8>, id: &[u8; 4], payload: &[u8]) {
    out.extend_from_slice(id);
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(payload);
}

/// Builds the deterministic UNIF image a case asks for (`synthesize_unif` of
/// `synthetic_rom.c`).
pub fn synthesize_unif(rom: &Json) -> Result<Vec<u8>, String> {
    const MAX_CHUNK_KB: u64 = 64 * 1024;
    const MAX_PRG_CHUNKS: usize = 10;

    let board = rom
        .get("board")
        .and_then(Json::as_str)
        .ok_or_else(|| "rom.board is required for UNIF cases".to_string())?;
    let board_size = board.len() + 1;
    if !(4..=256).contains(&board_size) {
        return Err("rom.board must be a 3..255 byte UNIF board name".to_string());
    }

    let mirror = rom.get("mirroring").and_then(Json::as_str).unwrap_or("H");
    let mirror_byte = match mirror {
        "H" | "horizontal" => 0u8,
        "V" | "vertical" => 1,
        "0" | "single0" => 2,
        "1" | "single1" => 3,
        "4" | "four_screen" => 4,
        "5" | "mapper_controlled" => 5,
        _ => return Err("invalid UNIF rom.mirroring".to_string()),
    };
    let has_tv = rom.get("tv_system").is_some();
    let tvci = match rom.get("tv_system").and_then(Json::as_str) {
        Some("ntsc") | None => 0u8,
        Some("pal") => 1,
        Some(_) => return Err("invalid UNIF rom.tv_system".to_string()),
    };
    let battery = match rom.get("battery") {
        None => false,
        Some(value) => value
            .as_bool()
            .ok_or_else(|| "rom.battery must be boolean".to_string())?,
    };
    // Validated here, applied by the runner after power-on.
    rom_field(rom, "dip", 0, 255)?;

    let mut chunks: Vec<usize> = Vec::new();
    let mut prg_size = 0usize;
    let prg_field = rom.get("prg_kb");
    let split = rom.get("prg_chunks_kb");
    if let Some(split) = split {
        if prg_field.is_some() {
            return Err("rom.prg_chunks_kb must be used without rom.prg_kb".to_string());
        }
        let split = split
            .as_array()
            .ok_or_else(|| "rom.prg_chunks_kb must be an array".to_string())?;
        for entry in split {
            let kb = entry
                .as_number()
                .filter(|value| (1..=MAX_CHUNK_KB as i64).contains(value))
                .ok_or_else(|| format!("rom.prg_chunks_kb takes sizes in 1..{MAX_CHUNK_KB}"))?
                as usize;
            if chunks.len() == MAX_PRG_CHUNKS {
                return Err(format!(
                    "rom.prg_chunks_kb takes up to {MAX_PRG_CHUNKS} sizes"
                ));
            }
            chunks.push(kb * 1024);
            prg_size += kb * 1024;
        }
    } else {
        let kb = rom_field(rom, "prg_kb", 0, MAX_CHUNK_KB)? as usize;
        if kb > 0 {
            chunks.push(kb * 1024);
            prg_size = kb * 1024;
        }
    }
    if chunks.is_empty() {
        return Err(format!(
            "UNIF requires rom.prg_kb in 1..{MAX_CHUNK_KB} or nonempty rom.prg_chunks_kb"
        ));
    }
    let chr_kb = rom_field(rom, "chr_kb", 0, MAX_CHUNK_KB)? as usize;
    let chr_size = chr_kb * 1024;

    let prg_fill = rom.get("prg_fill").and_then(Json::as_str).unwrap_or("tag1k");
    let chr_fill = rom.get("chr_fill").and_then(Json::as_str).unwrap_or("tag1k");
    if !matches!(prg_fill, "tag1k" | "zero") || !matches!(chr_fill, "tag1k" | "zero") {
        return Err("rom.prg_fill and rom.chr_fill must be tag1k or zero".to_string());
    }

    let mut prg = vec![0u8; prg_size];
    let mut chr = vec![0u8; chr_size];
    if prg_fill == "tag1k" {
        fill_tags(&mut prg, 0xA5, 0x5A, false);
    }
    if chr_fill == "tag1k" {
        fill_tags(&mut chr, 0x3C, 0xC3, false);
    }
    apply_unif_patches(rom, "patches", "prg", &mut prg, &mut chr)?;
    apply_unif_patches(rom, "chr_patches", "chr", &mut prg, &mut chr)?;

    let mut data = vec![0u8; 32];
    data[..4].copy_from_slice(b"UNIF");
    let mut board_name = board.as_bytes().to_vec();
    board_name.push(0);
    write_unif_chunk(&mut data, b"MAPR", &board_name);
    write_unif_chunk(&mut data, b"MIRR", &[mirror_byte]);
    if battery {
        write_unif_chunk(&mut data, b"BATR", &[1]);
    }
    if has_tv {
        write_unif_chunk(&mut data, b"TVCI", &[tvci]);
    }
    let mut offset = 0usize;
    for (index, size) in chunks.iter().enumerate() {
        let mut id = *b"PRG0";
        id[3] = b'0' + index as u8;
        write_unif_chunk(&mut data, &id, &prg[offset..offset + size]);
        offset += size;
    }
    if chr_size > 0 {
        write_unif_chunk(&mut data, b"CHR0", &chr);
    }
    Ok(data)
}

/// Builds the deterministic NES 2.0 image a case asks for.
fn synthesize_nes2(rom: &Json) -> Result<Vec<u8>, String> {
    let mapper = rom_field(rom, "mapper", 0, 4095)?;
    if rom.get("mapper").is_none() {
        return Err("rom.mapper is required".to_string());
    }
    let submapper = rom_field(rom, "submapper", 0, 15)?;
    let prg_16k = rom_field(rom, "prg_16k", 8, 65536)?;
    let chr_8k = rom_field(rom, "chr_8k", 8, 131072)?;
    let mut chr_ram_kb = rom_field(rom, "chr_ram_kb", 0, 2048)?;
    let chr_nvram_kb = rom_field(rom, "chr_nvram_kb", 0, 2048)?;
    let prg_ram_kb = rom_field(rom, "prg_ram_kb", 0, 2048)?;
    let prg_nvram_kb = rom_field(rom, "prg_nvram_kb", 0, 2048)?;
    // EEPROM headers can declare less than one KiB of PRG NVRAM.
    let prg_nvram_bytes = rom_field(rom, "prg_nvram_bytes", 0, 2048 * 1024)?;
    let misc_rom_kb = rom_field(rom, "misc_rom_kb", 0, 131072)?;
    // Validate the DIP field here; the runner applies it after power-on.
    rom_field(rom, "dip", 0, 255)?;

    if chr_8k == 0 && chr_ram_kb == 0 && chr_nvram_kb == 0 {
        chr_ram_kb = 8;
    }

    let battery = match rom.get("battery") {
        None => false,
        Some(value) => value
            .as_bool()
            .ok_or_else(|| "rom.battery must be boolean".to_string())?,
    };
    let mirroring = rom.get("mirroring").and_then(Json::as_str).unwrap_or("H");
    let tv_system = rom.get("tv_system").and_then(Json::as_str).unwrap_or("ntsc");
    let fill_mode = rom.get("fill_mode").and_then(Json::as_str).unwrap_or("tag1k");
    if mirroring.len() != 1 || !mirroring.chars().all(|c| "HV4".contains(c)) {
        return Err("rom.mirroring must be H, V or 4".to_string());
    }
    if !matches!(tv_system, "ntsc" | "pal" | "dendy") {
        return Err("rom.tv_system must be ntsc, pal or dendy".to_string());
    }
    if !matches!(fill_mode, "zero" | "tag1k") {
        return Err("rom.fill_mode must be zero or tag1k".to_string());
    }

    if prg_16k == 0 {
        return Err("PRG/CHR ROM size is not representable in NES 2.0".to_string());
    }
    if prg_nvram_kb != 0 && prg_nvram_bytes != 0 {
        return Err("specify only one of prg_nvram_kb and prg_nvram_bytes".to_string());
    }
    let mut header = [0u8; 16];
    header[..4].copy_from_slice(b"NES\x1a");
    let prg_upper = rom_size_upper(&mut header[4], prg_16k, 16384)?;
    // NES 2.0 sizes >= $F00 units keep the low byte in header[5]; the plain
    // upper byte otherwise.
    let mut chr_low = chr_8k as u8;
    let chr_upper = rom_size_upper(&mut chr_low, chr_8k, 8192)?;
    header[5] = chr_low;

    let ram = [
        ram_size_shift(prg_ram_kb)?,
        ram_size_shift_bytes(prg_nvram_kb * 1024 + prg_nvram_bytes)?,
        ram_size_shift(chr_ram_kb)?,
        ram_size_shift(chr_nvram_kb)?,
    ];
    header[6] = (((mapper & 15) as u8) << 4)
        | if battery { 2 } else { 0 }
        | match mirroring {
            "4" => 8,
            "V" => 1,
            _ => 0,
        };
    header[7] = ((mapper & 0xf0) as u8) | 8;
    header[8] = ((submapper as u8) << 4) | ((mapper >> 8) as u8);
    header[9] = (chr_upper << 4) | prg_upper;
    header[10] = (ram[1] << 4) | ram[0];
    header[11] = (ram[3] << 4) | ram[2];
    header[12] = match tv_system {
        "pal" => 1,
        "dendy" => 3,
        _ => 0,
    };
    header[14] = if misc_rom_kb > 0 { 1 } else { 0 };

    let prg_len = prg_16k as usize * 16384;
    let chr_len = chr_8k as usize * 8192;
    let misc_len = misc_rom_kb as usize * 1024;
    let mut data = vec![0u8; 16 + prg_len + chr_len + misc_len];
    data[..16].copy_from_slice(&header);

    if fill_mode == "tag1k" {
        let regions = [
            (16usize, prg_len, 0xa5u8, 0x5au8),
            (16 + prg_len, chr_len, 0x3cu8, 0xc3u8),
            (16 + prg_len + chr_len, misc_len, 0xccu8, 0x33u8),
        ];
        for (index, (start, len, low_tag, high_tag)) in regions.iter().enumerate() {
            for page in 0..len / 1024 {
                let tag = start + page * 1024;
                data[tag] = page as u8;
                data[tag + 1] = (page >> 8) as u8;
                if index == 2 {
                    data[tag + 2] = *low_tag;
                    data[tag + 3] = *high_tag;
                } else {
                    data[tag + 2] = data[tag] ^ *low_tag;
                    data[tag + 3] = data[tag + 1] ^ *high_tag;
                }
            }
        }
    }

    let regions = [
        Region {
            name: "prg",
            start: 16,
            len: prg_len,
        },
        Region {
            name: "chr",
            start: 16 + prg_len,
            len: chr_len,
        },
        Region {
            name: "misc",
            start: 16 + prg_len + chr_len,
            len: misc_len,
        },
    ];
    if let Some(patches) = rom.get("patches") {
        let patches = patches
            .as_array()
            .ok_or_else(|| "rom.patches must be an array".to_string())?;
        for (number, patch) in patches.iter().enumerate() {
            let region_name = patch
                .get("region")
                .and_then(Json::as_str)
                .ok_or_else(|| format!("rom patch {} has no region", number + 1))?;
            let region = regions
                .iter()
                .find(|region| region.name == region_name)
                .ok_or_else(|| format!("rom patch {} has an invalid region", number + 1))?;
            let mut offset = patch
                .get("offset")
                .and_then(Json::as_number)
                .ok_or_else(|| format!("rom patch {} has no offset", number + 1))?;
            if offset < 0 || offset as usize > region.len {
                return Err(format!("rom patch {} offset out of range", number + 1));
            }
            let bytes = patch
                .get("bytes")
                .and_then(Json::as_array)
                .ok_or_else(|| format!("rom patch {} has no bytes array", number + 1))?;
            for byte in bytes {
                let value = byte
                    .as_number()
                    .filter(|value| (0..=255).contains(value))
                    .ok_or_else(|| {
                        format!(
                            "rom patch {} has an invalid byte at {} offset {offset}",
                            number + 1,
                            region_name
                        )
                    })?;
                let index = region.start + offset as usize;
                if index >= region.start + region.len || index >= data.len() {
                    return Err(format!(
                        "rom patch {} writes past {} offset 0x{offset:X}",
                        number + 1,
                        region_name
                    ));
                }
                data[index] = value as u8;
                offset += 1;
            }
        }
    }
    Ok(data)
}

/// DIP value the case asks the runner to apply after power-on.
fn rom_dip(rom: &Json) -> u8 {
    rom_field(rom, "dip", 0, 255).unwrap_or(0) as u8
}

// ---------------------------------------------------------------------------
// Step execution
// ---------------------------------------------------------------------------

fn step_number(step: &Json, key: &str, max: i64) -> Result<i64, String> {
    let value = step
        .get(key)
        .and_then(Json::as_number)
        .ok_or_else(|| format!("{key} must be an integer in 0..{max}"))?;
    if value < 0 || value > max {
        return Err(format!("{key} must be an integer in 0..{max}"));
    }
    Ok(value)
}

fn step_mask(step: &Json) -> Result<u32, String> {
    match step.get("mask") {
        None => Ok(0xFF),
        Some(_) => Ok(step_number(step, "mask", 255)? as u32),
    }
}

fn mirroring_code(mirroring: Mirroring) -> u8 {
    match mirroring {
        Mirroring::Horizontal => b'H',
        Mirroring::Vertical => b'V',
        Mirroring::SingleLow => b'0',
        Mirroring::SingleHigh => b'1',
        Mirroring::FourScreen => b'4',
    }
}

fn assert_eq_step(
    case: &str,
    index: usize,
    op: &str,
    addr: u16,
    expect: i64,
    got: i64,
    mask: i64,
) -> Result<(), String> {
    if (got & mask) == (expect & mask) {
        Ok(())
    } else {
        Err(format!(
            "{case}, step {} ({op}): at 0x{addr:04X} expected 0x{expect:X}, got 0x{got:X} (mask 0x{mask:X})",
            index + 1
        ))
    }
}

/// CPU-cycle timeline shared by the steps (the reference runner's `timestamp`).
struct Timeline {
    cycle: i64,
    /// PPU-dot fraction folded into CPU cycles (`clock_ppu_dots`).
    fraction: u32,
    restart_scanline_sequence: bool,
}

impl Timeline {
    fn new() -> Timeline {
        Timeline {
            cycle: 0,
            fraction: 0,
            restart_scanline_sequence: false,
        }
    }
}

fn execute_step(
    emu: &mut Emulator,
    timeline: &mut Timeline,
    case: &str,
    index: usize,
    step: &Json,
) -> Result<(), String> {
    let op = step
        .get("op")
        .and_then(Json::as_str)
        .ok_or_else(|| format!("{case}, step {}: missing op", index + 1))?;
    let fail = |message: String| format!("{case}, step {} ({op}): {message}", index + 1);
    // Shared traces retain the reference runner's assertions. A documented
    // board difference can supply a separate expected result for this core.
    let expectation = if step.get("yukines_expect").is_some() {
        "yukines_expect"
    } else {
        "expect"
    };
    match op {
        "cpu_write" => {
            let addr = step_number(step, "addr", 0xFFFF)? as u16;
            let value = step_number(step, "val", 255)? as u8;
            emu.bus_mut().cpu_write(addr, value, timeline.cycle);
            // The reference runner tracks the PPU write address as `RefreshAddr`
            // and copies `TempAddr` into it on the second `$2006` write; this
            // core delays that copy by three dots, so commit it here to hand
            // the board the same VRAM address the reference sees.
            if addr == 0x2006 {
                emu.bus_mut().ppu.commit_pending_v();
            }
            Ok(())
        }
        "cpu_read" | "cpu_read16" => {
            let width = if op == "cpu_read16" { 2 } else { 1 };
            let addr = step_number(step, "addr", 0xFFFF)? as u16;
            let mask = if width == 2 {
                0xFFFF
            } else {
                i64::from(step_mask(step)?)
            };
            let expect = step_number(step, expectation, mask)?;
            let mut got = i64::from(emu.bus_mut().cpu_read(addr, timeline.cycle));
            if width == 2 {
                let high = emu.bus_mut().cpu_read(addr.wrapping_add(1), timeline.cycle);
                got |= i64::from(high) << 8;
            }
            assert_eq_step(case, index, op, addr, expect, got, mask)
        }
        "chr_write" => {
            let addr = step_number(step, "addr", 0x1FFF)? as u16;
            let value = step_number(step, "val", 255)? as u8;
            let ctx = PpuBusCtx::default();
            // The reference runner calls `PPU_hook(address)` before every CHR
            // and nametable access; boards like mapper 514 re-map CHR from it.
            emu.cart_mut().ppu_clock(addr, &ctx);
            emu.cart_mut().ppu_write(addr, value, &ctx);
            Ok(())
        }
        "chr_read" | "chr_read16" => {
            let width = if op == "chr_read16" { 2 } else { 1 };
            let max = if width == 2 { 0x1FFE } else { 0x1FFF };
            let addr = step_number(step, "addr", max)? as u16;
            let mask = if width == 2 {
                0xFFFF
            } else {
                i64::from(step_mask(step)?)
            };
            let expect = step_number(step, expectation, mask)?;
            let ctx = PpuBusCtx::default();
            emu.cart_mut().ppu_clock(addr, &ctx);
            let mut got = i64::from(emu.cart_mut().ppu_read(addr, &ctx));
            if width == 2 {
                emu.cart_mut().ppu_clock(addr.wrapping_add(1), &ctx);
                let high = emu.cart_mut().ppu_read(addr.wrapping_add(1), &ctx);
                got |= i64::from(high) << 8;
            }
            assert_eq_step(case, index, op, addr, expect, got, mask)
        }
        "nt_write" => {
            let addr = step_number(step, "addr", 0x2FFF)? as u16;
            if addr < 0x2000 {
                return Err(fail("nametable address must be in 0x2000..0x2fff".to_string()));
            }
            let value = step_number(step, "val", 255)? as u8;
            let ctx = PpuBusCtx::default();
            emu.cart_mut().ppu_clock(addr, &ctx);
            let Emulator { machine, .. } = emu;
            let core = machine.as_mut().expect("loaded machine");
            core.bus
                .ppu
                .poke_nametable(&mut core.bus.cart, None, addr, value);
            Ok(())
        }
        "nt_read" => {
            let addr = step_number(step, "addr", 0x2FFF)? as u16;
            if addr < 0x2000 {
                return Err(fail("nametable address must be in 0x2000..0x2fff".to_string()));
            }
            let expect = step_number(step, expectation, 255)?;
            let ctx = PpuBusCtx::default();
            emu.cart_mut().ppu_clock(addr, &ctx);
            let got = i64::from(emu.bus().peek_nametable(addr));
            assert_eq_step(case, index, op, addr, expect, got, 0xFF)
        }
        "expect_mirror" => {
            let wanted = step
                .get("yukines_expect")
                .or_else(|| step.get("val"))
                .and_then(Json::as_str)
                .filter(|value| value.len() == 1 && "HV014".contains(*value))
                .ok_or_else(|| fail("val must be H, V, 0, 1 or 4".to_string()))?;
            let actual = mirroring_code(emu.cart().data.mirroring);
            if actual == wanted.as_bytes()[0] {
                Ok(())
            } else {
                Err(fail(format!(
                    "expected mirroring {wanted}, got {}",
                    actual as char
                )))
            }
        }
        "open_bus" => {
            let value = step_number(step, "val", 255)? as u8;
            emu.bus_mut().open_bus = value;
            Ok(())
        }
        "cpu_tick" => {
            let cycles = step_number(step, "cycles", i32::MAX as i64)?;
            for _ in 0..cycles {
                timeline.cycle += 1;
                emu.bus_mut().tick_cart();
            }
            Ok(())
        }
        "ppu_scanline" => {
            let lines = step_number(step, "count", i32::MAX as i64)?;
            // The C runner restarts its synthetic line number on soft reset.
            // Apply that convention only to explicit scanline steps.
            if lines > 0 && std::mem::take(&mut timeline.restart_scanline_sequence) {
                emu.bus_mut().ppu.scanline = 0;
                emu.bus_mut().ppu.dot = 0;
            }
            let pal = matches!(emu.bus().machine, yukines_core::Machine::Pal);
            let divisor = if pal { 16 } else { 3 };
            let step = if pal { 5 } else { 1 };
            for _ in 0..lines * 341 {
                emu.bus_mut().tick_ppu();
                timeline.fraction += step;
                while timeline.fraction >= divisor {
                    timeline.fraction -= divisor;
                    timeline.cycle += 1;
                    emu.bus_mut().tick_cart();
                }
            }
            Ok(())
        }
        "step_frames" => {
            let frames = step_number(step, "frames", i32::MAX as i64)?;
            for _ in 0..frames {
                emu.step_frame();
            }
            Ok(())
        }
        "expect_irq" => {
            let wanted = step
                .get("yukines_expect")
                .or_else(|| step.get("val"))
                .and_then(Json::as_bool)
                .ok_or_else(|| fail("val must be boolean".to_string()))?;
            let actual = emu.cart().irq_line();
            if actual == wanted {
                Ok(())
            } else {
                Err(fail(format!(
                    "expected IRQ {}, got {}",
                    if wanted { "asserted" } else { "clear" },
                    if actual { "asserted" } else { "clear" }
                )))
            }
        }
        "set_dip" => {
            let value = step_number(step, "val", 255)? as u8;
            if !emu.set_dip_switch(value) {
                return Err(fail(format!(
                    "mapper {} has no accessible DIP field",
                    emu.cart().data.mapper_number
                )));
            }
            Ok(())
        }
        "soft_reset" => {
            emu.soft_reset();
            timeline.fraction = 0;
            timeline.restart_scanline_sequence = true;
            Ok(())
        }
        "set_pad" => {
            let buttons = step_number(step, "val", 255)? as u8;
            emu.set_buttons1(buttons);
            Ok(())
        }
        "set_key" => {
            let key = step_number(step, "key", 255)? as u8;
            let pressed = step
                .get("val")
                .and_then(Json::as_bool)
                .ok_or_else(|| fail("val must be boolean".to_string()))?;
            emu.set_keyboard_key(key, pressed);
            Ok(())
        }
        other => Err(fail(format!("unknown operation {other:?}"))),
    }
}

// ---------------------------------------------------------------------------
// Case runner
// ---------------------------------------------------------------------------

/// Observable mapping/register state used by the save-state round trip check.
///
/// `CartData::dip_switch` is host configuration rather than board state (the
/// live DIP lives inside the mapper and is serialized there), so it is not part
/// of the snapshot; `set_dip` probes below cover its effect on decoding.
fn snapshot(emu: &mut Emulator) -> Vec<u8> {
    let mut out = Vec::with_capacity(16);
    out.push(mirroring_code(emu.cart().data.mirroring));
    // A distinctive open bus makes M435's read interception observable.
    let saved_bus = emu.bus().open_bus;
    emu.bus_mut().open_bus = 0xA5;
    for addr in [0x6000u16, 0x7FFF, 0x8000, 0xA000, 0xC000, 0xE000] {
        out.push(emu.bus().peek(addr));
    }
    emu.bus_mut().open_bus = saved_bus;
    let wram = &emu.cart().data.wram;
    out.push(wram.first().copied().unwrap_or(0));
    out.push(wram.last().copied().unwrap_or(0));
    let pctx = PpuBusCtx::default();
    for addr in [0x0000u16, 0x1000, 0x1FFF] {
        out.push(emu.cart_mut().ppu_read(addr, &pctx));
    }
    out
}

/// Runs one case: synthesize the ROM, execute every step, then round-trip a
/// save state and re-check the observable mapping.
pub fn run_case(case: &Case) -> Result<(), String> {
    if !case.unif {
        let rom_mapper = case
            .rom
            .get("mapper")
            .and_then(Json::as_number)
            .ok_or_else(|| format!("{}: rom.mapper must be an integer", case.name))?;
        if rom_mapper != i64::from(case.mapper) {
            return Err(format!(
                "{}: case.mapper must match rom.mapper",
                case.name
            ));
        }
    }
    let rom = synthesize_rom(&case.rom).map_err(|e| format!("{}: {e}", case.name))?;
    let extension = if case.unif { "unf" } else { "nes" };

    let mut emu = Emulator::new();
    emu.config.load_battery_from_disk = false;
    emu.config.auto_save_battery = false;
    emu.load_rom_from_bytes(&rom, &format!("case-{}.{extension}", case.name))
        .map_err(|e| format!("{}: cannot load synthetic ROM: {e}", case.name))?;
    // UNIF cases are addressed by board name, not by mapper number: only the
    // header-driven batches pin the numeric ID.
    if !case.unif && emu.cart().data.mapper_number != case.mapper {
        return Err(format!(
            "{}: board reports mapper {}, expected {}",
            case.name,
            emu.cart().data.mapper_number,
            case.mapper
        ));
    }

    // The reference runner pokes the DIP byte unconditionally after loading
    // (`runner_set_dip`), so a board whose DIP field sums to a non-zero
    // power-on default (mapper 264's solder pad) sees it cleared here.
    let dip = rom_dip(&case.rom);
    if !emu.set_dip_switch(dip) && dip != 0 {
        return Err(format!(
            "{}: mapper {} has no accessible DIP field",
            case.name, case.mapper
        ));
    }

    let mut timeline = Timeline::new();
    for (index, step) in case.steps.iter().enumerate() {
        execute_step(&mut emu, &mut timeline, &case.name, index, step)?;
    }

    // Save/load round trip: the snapshot must be restored *into a fresh
    // machine*, otherwise a field that `load_state` silently forgets still
    // looks correct because the running machine never cleared it.
    // Snapshot reads can clock a PPU latch or scanline counter. Compare
    // the serialized machines before probing either one, then apply the
    // same sequence of reads to both and compare the resulting states.
    let state = emu
        .save_state()
        .map_err(|e| format!("{}: save_state failed: {e}", case.name))?;
    let before = snapshot(&mut emu);
    let probed = emu
        .save_state()
        .map_err(|e| format!("{}: post-probe save failed: {e}", case.name))?;
    drop(emu);

    let mut restored = Emulator::new();
    restored.config.load_battery_from_disk = false;
    restored.config.auto_save_battery = false;
    restored
        .load_rom_from_bytes(&rom, &format!("case-{}.{extension}", case.name))
        .map_err(|e| format!("{}: cannot reload synthetic ROM: {e}", case.name))?;
    restored
        .load_state(&state)
        .map_err(|e| format!("{}: load_state failed: {e}", case.name))?;
    // Saving the restored machine again must reproduce the snapshot byte for
    // byte, which catches fields `save_state` writes but `load_state` ignores.
    let again = restored
        .save_state()
        .map_err(|e| format!("{}: second save_state failed: {e}", case.name))?;
    if again != state {
        let at = again
            .iter()
            .zip(state.iter())
            .position(|(a, b)| a != b)
            .unwrap_or_else(|| again.len().min(state.len()));
        return Err(format!(
            "{}: state saved by the restored machine differs at byte {at} ({} vs {} bytes)",
            case.name,
            state.len(),
            again.len()
        ));
    }
    let after = snapshot(&mut restored);
    if before != after {
        return Err(format!(
            "{}: save-state round trip changed the mapping ({before:02X?} != {after:02X?})",
            case.name
        ));
    }

    let probed_again = restored
        .save_state()
        .map_err(|e| format!("{}: restored post-probe save failed: {e}", case.name))?;
    if probed != probed_again {
        return Err(format!("{}: bus reads diverged after load", case.name));
    }
    Ok(())
}
