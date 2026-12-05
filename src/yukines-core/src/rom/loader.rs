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
use crate::rom::patcher;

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

/// Parses an iNES 1.0 / NES 2.0 image into cartridge data.
///
/// Mirrors `RomLoader.LoadFromBytes` field by field, including NES 2.0
/// exponent-multiplier ROM sizing, byte 10 WRAM sizing and byte 11 CHR-RAM.
pub fn parse_ines(data: &[u8], path: &str) -> EmuResult<CartData> {
    if !is_ines(data) {
        return Err(EmuError::invalid_rom(format!(
            "Not a valid iNES file: {path}"
        )));
    }

    let prg_banks = data[4] as usize;
    let chr_banks = data[5] as usize;
    let flags6 = data[6];
    let flags7 = data[7];

    let nes2 = (flags7 & 0x0C) == 0x08;
    let mut mapper = ((flags7 & 0xF0) | (flags6 >> 4)) as u16;
    let mut submapper = 0u8;
    if nes2 {
        mapper |= ((data[8] & 0x0F) as u16) << 8;
        submapper = data[8] >> 4;
    }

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

    let prg_size = if nes2 {
        decode_rom_size(data[4], (data[9] & 0x0F) as usize, 16384)?
    } else {
        prg_banks * 16384
    };
    let chr_size = if nes2 {
        decode_rom_size(data[5], (data[9] >> 4) as usize, 8192)?
    } else {
        chr_banks * 8192
    };

    let chr_ram_size = if nes2 {
        decode_ram_size((data[11] & 0x0F) as usize) + decode_ram_size((data[11] >> 4) as usize)
    } else if chr_size == 0 {
        8192
    } else {
        0
    };

    let mut offset = 16usize;
    let mut trainer_data = Vec::new();
    if trainer {
        if data.len() < offset + 512 {
            return Err(EmuError::invalid_rom(format!(
                "Truncated iNES trainer: {path}"
            )));
        }
        trainer_data = data[offset..offset + 512].to_vec();
        offset += 512;
    }

    let console_type = flags7 & 0x03;
    let console_kind = match console_type {
        3 if nes2 => ConsoleKind::from_header_code(data[13] & 0x0F),
        3 => ConsoleKind::Standard,
        code => ConsoleKind::from_header_code(code),
    };
    let mut cart = CartData {
        rom_path: path.to_string(),
        battery,
        trainer,
        trainer_data,
        input_device: if nes2 { data[15] } else { 0 },
        console_type,
        console_kind,
        vs_ppu_model: if nes2 && console_type == 1 {
            data[13] & 0x0F
        } else {
            0
        },
        vs_hardware_type: if nes2 && console_type == 1 {
            data[13] >> 4
        } else {
            0
        },
        tv_system: if nes2 {
            data[12] & 0x03
        } else {
            data[9] & 0x01
        },
        mapper_number: mapper,
        submapper,
        nes2,
        mirroring,
        prg: vec![0u8; prg_size],
        chr_rom_size: chr_size,
        chr_ram_size,
        ..CartData::default()
    };

    if nes2 {
        // NES 2.0 byte 10: low nibble = volatile PRG RAM, high = battery NVRAM
        cart.prg_ram_size = decode_ram_size((data[10] & 0x0F) as usize);
        cart.prg_ram_save_size = decode_ram_size((data[10] >> 4) as usize);
        let wram_total = cart.prg_ram_size + cart.prg_ram_save_size;
        if wram_total > cart.wram.len() {
            cart.resize_wram_from_header(wram_total);
        }
    }

    let prg_copy = prg_size.min(data.len().saturating_sub(offset));
    cart.prg[..prg_copy].copy_from_slice(&data[offset..offset + prg_copy]);
    offset += prg_size;

    if chr_size > 0 {
        cart.chr = vec![0u8; chr_size];
        let chr_data = data.get(offset..).unwrap_or_default();
        let chr_copy = chr_size.min(chr_data.len());
        cart.chr[..chr_copy].copy_from_slice(&chr_data[..chr_copy]);
    } else {
        cart.chr = vec![0u8; chr_ram_size.max(8192)];
        cart.chr_is_ram = true;
    }
    offset += chr_size;

    // Byte 14 counts ROMs. Their sizes are determined by the board.
    if nes2 && (data[14] & 0x03) > 0 {
        cart.misc_rom = data.get(offset..).unwrap_or_default().to_vec();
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
    let mut cart = Cartridge::new(cart_data, mapper);
    if cart.data.trainer {
        let trainer = cart.data.trainer_data.clone();
        cart.load_trainer(&trainer);
    }
    if load_battery_from_disk {
        load_battery_if_present(&mut cart, path)?;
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
        load_battery_if_present(&mut cart, path)?;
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
        ..CartData::default()
    };
    let mapper = crate::mappers::m000_099::mapper020::MapperFds::new(image.sides, image.fingerprint);
    let mut cart = Cartridge::new(cart_data, Box::new(mapper));
    if load_battery_from_disk {
        let save = std::path::Path::new(path).with_extension("sav");
        if save.exists() {
            cart.load_battery(&save)?;
        }
    }
    Ok(cart)
}

/// Loads a ROM from a file, dispatching on container format.
///
/// UNIF boards go through the native UNIF loader; everything else parses as
/// iNES/NES 2.0. When `auto_patch` is set, a sidecar `.ips`/`.ups`/`.bps` patch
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

/// Loads a battery image sitting next to the ROM, when present.
fn load_battery_if_present(cart: &mut Cartridge, path: &str) -> EmuResult<()> {
    if !cart.data.battery || path.is_empty() {
        return Ok(());
    }
    let sav = std::path::Path::new(path).with_extension("sav");
    if sav.exists() {
        cart.load_battery(&sav)?;
    }
    Ok(())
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
