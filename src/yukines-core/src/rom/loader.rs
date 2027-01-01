//! ROM container loading and format parsing: plain files, ZIP containers,
//! iNES/NES 2.0 images.
//!
//! The loader produces [`CartData`]; Cartridge itself carries no format
//! knowledge. Mapper instantiation is staged: `mappers::registry` consumes the
//! parsed data once the board families are ported (P2 onwards).

use std::io::Read;

use crate::error::{EmuError, EmuResult};
use crate::ppu::Mirroring;
use crate::rom::cartridge::{CartData, Cartridge, ConsoleKind};
use crate::rom::{header_db, patcher, quirks};

/// Extensions treated as ROM payloads inside a ZIP container.
const ZIP_ROM_EXTENSIONS: [&str; 5] = ["nes", "fds", "unf", "nsf", "nsfe"];

/// Reads ROM bytes from a plain file or the first ROM entry of a ZIP.
pub fn read_rom_bytes(path: &std::path::Path) -> EmuResult<Vec<u8>> {
    let raw = std::fs::read(path)?;
    unpack_zip(&raw, path)
}

/// Returns the original image, or the first supported entry of an in-memory ZIP.
pub fn unpack_zip(raw: &[u8], path: &std::path::Path) -> EmuResult<Vec<u8>> {
    if raw.len() >= 4 && raw[0] == b'P' && raw[1] == b'K' {
        return read_first_zip_entry(raw, path);
    }
    Ok(raw.to_vec())
}

fn read_first_zip_entry(raw: &[u8], path: &std::path::Path) -> EmuResult<Vec<u8>> {
    let cursor = std::io::Cursor::new(raw);
    let mut zip = zip::ZipArchive::new(cursor)
        .map_err(|e| EmuError::invalid_rom(format!("unreadable ZIP {}: {e}", path.display())))?;

    let mut chosen: Option<usize> = None;
    // First pass: prefer a known ROM extension; fall back to the first non-empty entry.
    for i in 0..zip.len() {
        let entry = zip.by_index(i).map_err(|e| {
            EmuError::invalid_rom(format!("unreadable ZIP entry in {}: {e}", path.display()))
        })?;
        if entry.size() == 0 || entry.is_dir() {
            continue;
        }
        let is_rom = std::path::Path::new(entry.name())
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| ZIP_ROM_EXTENSIONS.iter().any(|k| e.eq_ignore_ascii_case(k)))
            .unwrap_or(false);
        if is_rom {
            chosen = Some(i);
            break;
        }
        if chosen.is_none() {
            chosen = Some(i);
        }
    }

    let index = chosen
        .ok_or_else(|| EmuError::invalid_rom(format!("ZIP contains no ROM: {}", path.display())))?;
    let mut entry = zip.by_index(index).map_err(|e| {
        EmuError::invalid_rom(format!("unreadable ZIP entry in {}: {e}", path.display()))
    })?;
    let mut data = Vec::with_capacity(entry.size().min(usize::MAX as u64) as usize);
    entry.read_to_end(&mut data).map_err(|e| {
        EmuError::invalid_rom(format!("cannot read ZIP entry in {}: {e}", path.display()))
    })?;
    Ok(data)
}

/// True when the image is a standard iNES/NES 2.0 header.
pub fn is_ines(data: &[u8]) -> bool {
    data.len() >= 16 && &data[0..4] == b"NES\x1a"
}

/// Parses an iNES 1.0 / NES 2.0 image (or a known headerless ROM matching
/// `nes20db`) into cartridge data.
///
/// Legacy iNES 1.0 headers are upgraded from the built-in NES 2.0 database
/// on an exact payload match. Explicit NES 2.0 headers bypass that upgrade.
/// Only exact matches for known malformed NES 2.0 headers are corrected.
pub fn parse_ines(data: &[u8], path: &str) -> EmuResult<CartData> {
    if !is_ines(data) {
        if !data.is_empty() {
            let payload_crc = patcher::crc32(&[data]);
            if let Some(db_header) = header_db::lookup_header(payload_crc) {
                if headerless_payload_matches(&db_header, data.len())? {
                    return parse_ines_parts(&db_header, data, path);
                }
            }
        }
        if let Some(header) = quirks::headerless_fallback(path, data.len()) {
            return parse_ines_parts(&header, data, path);
        }
        return Err(EmuError::invalid_rom(format!(
            "Not a valid iNES file: {path}"
        )));
    }

    let payload = &data[16..];
    // FM2 uses the image header before database corrections or board mutations.
    let header = data.first_chunk::<16>().unwrap();
    let nes2 = header[7] & 0x0c == 8;
    let corrected = if nes2 {
        header_db::lookup_nes2_correction(header, || patcher::crc32(&[payload]))
    } else {
        header_db::lookup_header(patcher::crc32(&[payload]))
            .or_else(|| legacy_board_header(header, payload))
    };
    let mut cart = parse_ines_parts(corrected.as_ref().unwrap_or(header), payload, path)?;
    cart.legacy_ines = !nes2;
    let (mut prg, chr) = rom_sizes(header, nes2, payload.len())?;
    if !nes2 && prg == 0 {
        prg = 256 << 14;
    }
    let rounded = |n: usize| {
        if n == 0 {
            Ok(0)
        } else {
            n.checked_next_power_of_two()
                .ok_or_else(|| EmuError::invalid_rom("ROM too large"))
        }
    };
    let vrom = if nes2 && header[9] & 0xf0 == 0xf0 {
        chr
    } else {
        rounded(chr)?
    };
    let offset = if header[6] & 4 != 0 { 512 } else { 0 };
    let bytes = payload.get(offset..).unwrap_or_default();
    let (program, rest) = bytes.split_at(prg.min(bytes.len()));
    let graphics = &rest[..chr.min(rest.len())];
    cart.fm2_rom_md5 = Some(super::md5::digest(&[
        (program, rounded(prg)? - program.len()),
        (graphics, vrom - graphics.len()),
    ]));
    Ok(cart)
}

fn has_mmc3_page_setters(trainer: &[u8]) -> bool {
    // Independent page setters store a register or a stacked value at
    // $8001 and return. One slot can be initialized by an immediate load.
    // A straight-line MMC3 initialization sequence alone is insufficient.
    let mut seen = 0u8;
    let mut callable = 0u8;
    for code in trainer.windows(11) {
        let [0xA9, select, 0x8D, 0, 0x80, tail @ ..] = code else {
            continue;
        };
        let slot = match select {
            0x06 => 1,
            0x07 => 2,
            0x46 => 4,
            _ => continue,
        };
        match tail {
            [0x8C..=0x8E, 1, 0x80, 0x60, ..]
            | [0x68, 0x8C..=0x8E, 1, 0x80, 0x60, ..]
            | [0x8A | 0x98, 0x8D, 1, 0x80, 0x68, 0x60] => callable |= slot,
            [0xA9, _, 0x8D, 1, 0x80, ..] => {}
            _ => continue,
        }
        seen |= slot;
    }
    seen == 7 && callable.count_ones() >= 2
}

// Only used for unrecognized iNES images. Keep an explicit NES 2.0 header
// and a full database match authoritative over any board-family signature.
fn legacy_board_header(header: &[u8; 16], payload: &[u8]) -> Option<[u8; 16]> {
    // Old dump tools wrote their names over the upper mapper bits and TV byte.
    if header[7..].starts_with(b"DiskDude")
        || header[7..] == *b"demiforce"
        || header[7..] == *b"DisNi0330"
        || header[7..].starts_with(b"\xff\xff\xffNi03")
        || header[7..] == *b"\x02\x03\x0FNi0330"
    {
        let mut clean = *header;
        clean[7..].fill(0);
        return Some(clean);
    }
    // Early MMC3 conversions put independent $8000, $A000 and $C000
    // page setters in a trainer. On a stock MMC3, $06 and $46 would
    // instead move the same register and swap the fixed page.
    if header[6] & 0xFC == 0x44 && header[7] == 0 && has_mmc3_page_setters(payload.get(..512)?) {
        let mut clean = *header;
        clean[7] = 0x60; // Mapper 100
        quirks::adjust_trainer_chr_size(&mut clean, payload.len());
        return Some(clean);
    }
    quirks::legacy_prg_header(header, payload)
}

fn mapper_id(header: &[u8; 16], nes2: bool) -> (u16, u8) {
    let low = u16::from((header[7] & 0xF0) | (header[6] >> 4));
    if nes2 {
        (low | (u16::from(header[8] & 0x0F) << 8), header[8] >> 4)
    } else {
        (low, 0)
    }
}

fn rom_sizes(header: &[u8; 16], nes2: bool, payload_len: usize) -> EmuResult<(usize, usize)> {
    let high = if nes2 { header[9] as usize } else { 0 };
    let prg = decode_rom_size(header[4], high & 15, 16384)?;
    let chr = decode_rom_size(header[5], high >> 4, 8192)?;
    // NX-85 has one 256 MiB chip shared by the program and pattern buses.
    // Require the complete chip so a short header cannot request a large
    // zero-filled allocation or extra work computing the movie checksum.
    if prg == 256 << 20
        && chr == 0
        && payload_len == prg
        && mapper_id(header, nes2) == (296, 0)
        && header[7] & 3 == 3
        && header[13] & 0x0F == ConsoleKind::Vt32 as u8
        && header[6] & 4 == 0
        && header[14] & 3 == 0
    {
        return Ok((prg, 0));
    }
    // Bound both allocation and padding work for exponent-encoded sizes.
    if prg > 128 << 20 || chr > 128 << 20 {
        return Err(EmuError::invalid_rom("ROM too large"));
    }
    Ok((prg, chr))
}

fn headerless_payload_matches(header: &[u8; 16], payload_len: usize) -> EmuResult<bool> {
    let trainer_size: usize = if (header[6] & 0x04) != 0 { 512 } else { 0 };
    let prg_size = decode_rom_size(header[4], (header[9] & 0x0F) as usize, 16384)?;
    let chr_size = decode_rom_size(header[5], (header[9] >> 4) as usize, 8192)?;
    let base = trainer_size
        .checked_add(prg_size)
        .and_then(|v| v.checked_add(chr_size))
        .unwrap_or(usize::MAX);
    let has_misc = (header[14] & 0x03) > 0;
    Ok(if has_misc {
        payload_len > base
    } else {
        payload_len == base
    })
}

fn parse_ines_parts(header: &[u8; 16], payload: &[u8], path: &str) -> EmuResult<CartData> {
    let flags6 = header[6];
    let flags7 = header[7];

    let nes2 = (flags7 & 0x0C) == 0x08;
    let (mapper, submapper) = mapper_id(header, nes2);

    let battery = (flags6 & 0x02) != 0;
    let trainer = (flags6 & 0x04) != 0;
    let four_screen = (flags6 & 0x08) != 0;
    let vertical = (flags6 & 0x01) != 0;

    let mut mirroring = if four_screen {
        Mirroring::FourScreen
    } else if vertical {
        Mirroring::Vertical
    } else {
        Mirroring::Horizontal
    };
    // Mapper 218 uses flags 6 bits 0/3 as CIRAM A10 wiring, not four-screen RAM.
    if mapper == 218 && four_screen {
        mirroring = if vertical {
            Mirroring::SingleHigh
        } else {
            Mirroring::SingleLow
        };
    }

    // UNROM-512 uses both mirroring bits. 8 selects a one-screen
    // latch, 9 wires the nametable bus to the last 8 KiB of CHR RAM.
    if matches!(mapper, 30 | 3870) && four_screen && !vertical {
        mirroring = Mirroring::SingleLow;
    }

    let (prg_size, chr_size) = rom_sizes(header, nes2, payload.len())?;

    let chr_ram_size = if nes2 {
        decode_ram_size((header[11] & 0x0F) as usize) + decode_ram_size((header[11] >> 4) as usize)
    } else if chr_size == 0 {
        8192
    } else {
        0
    };

    let mut offset = 0usize;
    let mut trainer_data = Vec::new();
    if trainer {
        if payload.len() < offset + 512 {
            return Err(EmuError::invalid_rom(format!(
                "Truncated iNES trainer: {path}"
            )));
        }
        trainer_data = payload[offset..offset + 512].to_vec();
        offset += 512;
    }

    // Bad dumps such as Wild Ball (NROM with 8 KiB dummy CHR-ROM on a CHR-RAM board)
    // declare both CHR-ROM and CHR-RAM in NES 2.0; NROM has no CHR banking so the
    // board's CHR-RAM takes precedence.
    let chr_ram_size = match mapper {
        // Legacy UNROM-512 images have no CHR RAM size field.
        30 if !nes2 && chr_size == 0 => 32 * 1024,
        // A legacy Yuxing dump has no size fields. Allow the full address
        // range of the computer's RAM latches unless the board specifies less.
        169 if !nes2 || chr_ram_size == 0 => 256 * 1024,
        // Subor LOGO needs six independent 4 KiB pages even without a RAM size hint.
        497 if chr_size == 0 && chr_ram_size == 0 => 32 * 1024,
        602 => chr_ram_size.max(512 * 1024),
        _ => chr_ram_size,
    };
    let use_chr_ram = matches!(mapper, 169 | 602) || chr_size == 0 || (mapper == 0 && chr_ram_size > 0);

    let console_type = flags7 & 0x03;
    let console_kind = match console_type {
        _ if matches!(mapper, 405 | 600..=602) => ConsoleKind::Um6578,
        3 if nes2 => ConsoleKind::from_header_code(header[13] & 0x0F),
        3 => ConsoleKind::Standard,
        code => ConsoleKind::from_header_code(code),
    };
    let mut cart = CartData {
        rom_path: path.to_string(),
        battery,
        trainer,
        trainer_data,
        input_device: if nes2 { header[15] } else { 0 },
        console_type,
        console_kind,
        vs_ppu_model: if nes2 && console_type == 1 {
            header[13] & 0x0F
        } else {
            0
        },
        vs_hardware_type: if nes2 && console_type == 1 {
            header[13] >> 4
        } else if !nes2 && console_type == 1 && mapper == 99 && prg_size == 0x10000 {
            // Legacy VS headers omit the cabinet type. Two full sets of
            // PRG sockets identify a dual board.
            5
        } else {
            0
        },
        tv_system: if nes2 {
            header[12] & 0x03
        } else {
            header[9] & 0x01
        },
        mapper_number: mapper,
        submapper,
        nes2,
        mirroring,
        prg: vec![0u8; prg_size],
        chr_rom_size: if use_chr_ram { 0 } else { chr_size },
        chr_ram_size,
        chr_ram_save_size: if nes2 { decode_ram_size((header[11] >> 4) as usize) } else { 0 },
        ..CartData::default()
    };

    if nes2 {
        // NES 2.0 byte 10: low nibble = volatile PRG RAM, high = battery NVRAM
        cart.prg_ram_size = decode_ram_size((header[10] & 0x0F) as usize);
        cart.prg_ram_save_size = decode_ram_size((header[10] >> 4) as usize);
        let wram_total = cart.prg_ram_size + cart.prg_ram_save_size;
        if wram_total > cart.wram.len() {
            cart.resize_wram_from_header(wram_total);
        }
    }

    if mapper == 169 && (!nes2 || cart.prg_ram_size + cart.prg_ram_save_size == 0) {
        cart.prg_ram_size = 1024 * 1024;
        cart.resize_wram_from_header(cart.prg_ram_size);
    }

    let prg_copy = prg_size.min(payload.len().saturating_sub(offset));
    cart.prg[..prg_copy].copy_from_slice(&payload[offset..offset + prg_copy]);
    offset += prg_size;

    if !use_chr_ram {
        cart.chr = vec![0u8; chr_size];
        let chr_data = payload.get(offset..).unwrap_or_default();
        let chr_copy = chr_size.min(chr_data.len());
        cart.chr[..chr_copy].copy_from_slice(&chr_data[..chr_copy]);
    } else {
        cart.chr = vec![0u8; chr_ram_size.max(8192)];
        cart.chr_is_ram = true;
    }
    offset += chr_size;

    // Byte 14 counts ROMs. Their sizes are determined by the board.
    if nes2 && (header[14] & 0x03) > 0 {
        cart.misc_rom = payload.get(offset..).unwrap_or_default().to_vec();
    }

    cart.rom_crc32 = patcher::crc32(&[
        &cart.prg,
        if cart.chr_is_ram {
            &[][..]
        } else {
            &cart.chr[..]
        },
    ]);
    Ok(cart)
}

/// Read only a named companion in the same directory. Bound both the
/// container and its decompressed entry before checking the payload.
pub(super) fn companion_prg(path: &str, name: &str, size: usize, crc: u32) -> EmuResult<Vec<u8>> {
    let image = std::path::Path::new(path);
    let read = |extension: &str| -> Option<Vec<u8>> {
        let file = std::fs::File::open(image.with_file_name(format!("{name}.{extension}"))).ok()?;
        let limit = (size + 16) as u64;
        let info = file.metadata().ok()?;
        if !info.is_file() || info.len() > limit * 2 {
            return None;
        }
        let mut buf = Vec::new();
        if extension == "zip" {
            let mut zip = zip::ZipArchive::new(file).ok()?;
            if zip.len() != 1 {
                return None;
            }
            zip.by_index(0)
                .ok()?
                .take(limit + 1)
                .read_to_end(&mut buf)
                .ok()?;
        } else {
            file.take(limit + 1).read_to_end(&mut buf).ok()?;
        }
        if !is_ines(&buf) || buf.len() != size + 16 || patcher::crc32(&[&buf[16..]]) != crc {
            return None;
        }
        Some(buf.split_off(16))
    };
    read("nes").or_else(|| read("zip")).ok_or_else(|| {
        EmuError::invalid_rom(format!(
            "This card requires {name}.nes or {name}.zip (PRG CRC32 {crc:08X}) beside the card."
        ))
    })
}

/// Builds a cartridge from an iNES/NES 2.0 image, instantiating the board.
pub fn load_from_bytes(data: &[u8], path: &str) -> EmuResult<Cartridge> {
    load_from_bytes_with_battery(data, path, true)
}

/// Builds an iNES/NES 2.0 cartridge with explicit disk-battery policy.
pub fn load_from_bytes_with_battery(
    data: &[u8],
    path: &str,
    load_battery_from_disk: bool,
) -> EmuResult<Cartridge> {
    let mut cart_data = parse_ines(data, path)?;
    let mapper = crate::mappers::registry::create_mapper(&mut cart_data)?;
    quirks::pair_learning_card(&mut cart_data)?;
    let mut cart = Cartridge::new(cart_data, mapper);
    if cart.data.trainer {
        let trainer = cart.data.trainer_data.clone();
        cart.load_trainer(&trainer);
    }
    if load_battery_from_disk {
        cart.load_battery_if_present()?;
    }
    Ok(cart)
}

/// Builds a cartridge from a UNIF image, instantiating the board.
pub fn load_unif(data: &[u8], path: &str) -> EmuResult<Cartridge> {
    load_unif_with_battery(data, path, true)
}

/// Builds a UNIF cartridge with explicit disk-battery policy.
pub fn load_unif_with_battery(
    data: &[u8],
    path: &str,
    load_battery_from_disk: bool,
) -> EmuResult<Cartridge> {
    let image = crate::rom::unif::parse(data, path)?;
    let mut cart_data = image.into_cart_data();
    let mapper = crate::mappers::registry::create_mapper(&mut cart_data)?;
    let mut cart = Cartridge::new(cart_data, mapper);
    if cart.data.trainer {
        let trainer = cart.data.trainer_data.clone();
        cart.load_trainer(&trainer);
    }
    if load_battery_from_disk {
        cart.load_battery_if_present()?;
    }
    Ok(cart)
}

/// Loads an FDS image with the given BIOS bytes.
pub fn load_fds(data: &[u8], path: &str, bios: &[u8]) -> EmuResult<Cartridge> {
    load_fds_with_battery(data, path, bios, true)
}

/// Builds an FDS cartridge with explicit disk-battery policy.
pub fn load_fds_with_battery(
    data: &[u8],
    path: &str,
    bios: &[u8],
    load_battery_from_disk: bool,
) -> EmuResult<Cartridge> {
    let image = crate::rom::fds::parse(data, bios)?;
    let cart_data = CartData {
        rom_path: path.to_string(),
        mapper_number: 20,
        prg: bios.to_vec(),
        wram: vec![0u8; 32768],
        prg_ram_size: 32768,
        prg_ram_save_size: 0,
        chr: vec![0u8; 8192],
        chr_is_ram: true,
        chr_ram_size: 8192,
        mirroring: Mirroring::Vertical,
        battery: true,
        is_qd: image.is_qd,
        ..CartData::default()
    };
    let mapper = crate::mappers::m000_099::mapper020::MapperFds::new(image.sides, image.fingerprint);
    let mut cart = Cartridge::new(cart_data, Box::new(mapper));
    if load_battery_from_disk {
        cart.load_battery_if_present()?;
    }
    Ok(cart)
}

/// Loads a ROM from a file, dispatching on container format.
///
/// UNIF boards go through the native UNIF loader; everything else parses as
/// iNES/NES 2.0. When `auto_patch` is set, a same-stem sidecar patch
/// next to the ROM is applied first.
pub fn load(path: &std::path::Path, auto_patch: bool) -> EmuResult<Cartridge> {
    load_with_battery(path, auto_patch, true)
}

/// Loads a cartridge from disk with explicit disk-battery policy.
pub fn load_with_battery(
    path: &std::path::Path,
    auto_patch: bool,
    load_battery_from_disk: bool,
) -> EmuResult<Cartridge> {
    let raw = read_rom_bytes(path)?;
    let path_str = path.to_string_lossy().to_string();
    if crate::rom::unif::is_unif(&raw) {
        return load_unif_with_battery(&raw, &path_str, load_battery_from_disk);
    }
    if crate::rom::fds::is_fds(&raw) {
        return Err(EmuError::invalid_rom(
            "FDS images need a BIOS: use Emulator::load_fds.",
        ));
    }
    let data = if auto_patch {
        patcher::try_auto_patch(&raw, &path_str)?
    } else {
        raw
    };
    load_from_bytes_with_battery(&data, &path_str, load_battery_from_disk)
}

/// NES 2.0 ROM size decode (`bankSize` is 16384 for PRG, 8192 for CHR).
fn decode_rom_size(lsb: u8, msb: usize, bank_size: usize) -> EmuResult<usize> {
    // A high nibble of $F selects exponent/multiplier notation:
    // size = 2^E * (2*M+1), E = lsb[7:2], M = lsb[1:0].
    if msb == 0x0F {
        let exponent = (lsb >> 2) as u32;
        let multiplier = (((lsb & 3) as u64) << 1) + 1;
        if exponent >= 31 {
            return Err(EmuError::invalid_rom("NES 2.0 ROM is too large"));
        }
        let size = (1u64 << exponent) * multiplier;
        if size > i32::MAX as u64 {
            return Err(EmuError::invalid_rom("NES 2.0 ROM is too large"));
        }
        return Ok(size as usize);
    }
    let banks = (msb << 8) | lsb as usize;
    banks
        .checked_mul(bank_size)
        .ok_or_else(|| EmuError::invalid_rom("NES 2.0 ROM is too large"))
}

/// NES 2.0 RAM size decode (`64 << shift`, 0 for shift 0).
fn decode_ram_size(shift: usize) -> usize {
    if shift == 0 {
        0
    } else {
        64usize << shift
    }
}
