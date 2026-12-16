//! One bounded chunk reader for standalone NSFe and appended NSF metadata.
use super::{EmuError, EmuResult, NsfHeader};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NsfTrack {
    pub label: String,
    pub author: String,
    pub time_ms: Option<u32>,
    pub fade_ms: Option<u32>,
    pub sound_effect: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NsfMetadata {
    /// Indexed by physical track, even when the playlist repeats a track.
    pub tracks: Vec<NsfTrack>,
    pub playlist: Vec<u8>,
    pub sound_effects: Vec<u8>,
    pub ripper: String,
    pub text: String,
    pub regions: u8,
    pub preferred_region: Option<u8>,
    pub mix_millibels: [Option<i16>; 8],
    pub ym2413: bool,
    pub patches: Vec<u8>,
}

impl NsfMetadata {
    /// Resolve a one-based playlist position, including repeated tracks.
    pub fn track(&self, song: i32) -> Option<&NsfTrack> {
        let pos = usize::try_from(song.checked_sub(1)?).ok()?;
        let physical = if self.playlist.is_empty() {
            pos
        } else {
            usize::from(*self.playlist.get(pos)?)
        };
        self.tracks.get(physical)
    }

    /// Combine the file's absolute device calibration with the user's relative
    /// channel volumes. Never feed already-scaled volumes back into this method.
    pub fn apply_mix(&self, volumes: &mut [i32]) {
        // Device levels relative to a full-scale APU square, in 1/100 dB.
        const BASE: [i16; 8] = [0, -20, 0, 1100, 700, 0, 1556, -130];
        for (channel, device) in [0, 0, 1, 1, 1, 4, 5, 2, 3, 6, 7].into_iter().enumerate() {
            if let (Some(mb), Some(volume)) = (self.mix_millibels[device], volumes.get_mut(channel))
            {
                let db = f64::from(mb) - f64::from(BASE[device]);
                *volume = (f64::from(*volume) * 10.0f64.powf(db / 2000.0))
                    .round()
                    .clamp(0.0, 3200.0) as i32;
            }
        }
    }
}

fn word(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([bytes[offset], bytes[offset + 1]])
}

fn string(bytes: &[u8]) -> String {
    let end = bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end]).trim_end().to_owned()
}

fn legacy_order(bytes: &[u8]) -> bool {
    // Older local files used ID before size and an eight-byte INFO.
    bytes
        .get(..4)
        .is_some_and(|tag| tag.iter().all(u8::is_ascii_alphanumeric))
}

fn chunk<'a>(input: &mut &'a [u8], legacy: bool) -> EmuResult<([u8; 4], &'a [u8])> {
    let Some((head, rest)) = input.split_at_checked(8) else {
        return Err(EmuError::invalid_rom("Truncated NSFe chunk header."));
    };
    let (first, last) = head.split_at(4);
    let (tag, size) = if legacy { (first, last) } else { (last, first) };
    let size = u32::from_le_bytes(size.try_into().unwrap()) as usize;
    let Some((data, remaining)) = rest.split_at_checked(size) else {
        return Err(EmuError::invalid_rom("NSFe chunk extends beyond the file."));
    };
    *input = remaining;
    Ok((tag.try_into().unwrap(), data))
}

fn check_features(flags: u8) -> EmuResult<u8> {
    if flags & 15 != 0 {
        return Err(EmuError::invalid_rom("Unsupported NSF2 feature flags."));
    }
    Ok(flags)
}

pub(super) fn parse(file: &[u8]) -> EmuResult<(NsfHeader, &[u8])> {
    let mut header = NsfHeader::default();
    let data = if let Some(chunks) = file.strip_prefix(b"NSFE") {
        header.version = 1;
        parse_chunks(chunks, &mut header, true)?
            .ok_or_else(|| EmuError::invalid_rom("NSFe: missing DATA."))?
    } else {
        if file.len() < 128 || !file.starts_with(b"NESM\x1a") {
            return Err(EmuError::invalid_rom("Not an NSF file."));
        }
        header.version = i32::from(file[5]);
        header.total_songs = i32::from(file[6].max(1));
        header.starting_song = i32::from(file[7].max(1));
        header.load_addr = word(file, 8);
        header.init_addr = word(file, 10);
        header.play_addr = word(file, 12);
        header.title = string(&file[14..46]);
        header.artist = string(&file[46..78]);
        header.copyright = string(&file[78..110]);
        header.ntsc_speed = word(file, 110);
        header.banks.copy_from_slice(&file[112..120]);
        header.banked = header.banks.iter().any(|&b| b != 0);
        header.pal_speed = word(file, 120);
        header.region = i32::from(file[122]);
        header.chips = file[123];
        if header.version >= 2 {
            header.features = check_features(file[124])?;
        }
        let len = u32::from_le_bytes([file[125], file[126], file[127], 0]) as usize;
        let body = &file[128..];
        let (program, tail) = if len == 0 || (header.version < 2 && len > body.len()) {
            (body, &[][..])
        } else {
            body.split_at_checked(len)
                .ok_or_else(|| EmuError::invalid_rom("Truncated NSF program."))?
        };
        if !tail.is_empty() || header.features & 0x80 != 0 {
            parse_chunks(tail, &mut header, false)?;
        }
        program
    };
    if header.load_addr < 0x6000 {
        return Err(EmuError::invalid_rom("NSF load address below $6000."));
    }
    let meta = &mut header.metadata;
    let count = header.total_songs as usize;
    meta.tracks.resize_with(count, NsfTrack::default);
    meta.sound_effects.retain(|&id| usize::from(id) < count);
    for &id in &meta.sound_effects {
        meta.tracks[usize::from(id)].sound_effect = true;
    }
    if meta.playlist.iter().any(|&id| usize::from(id) >= count) {
        return Err(EmuError::invalid_rom(
            "NSFe playlist refers to an unknown track.",
        ));
    }
    if !meta.playlist.is_empty() {
        header.total_songs = i32::try_from(meta.playlist.len())
            .map_err(|_| EmuError::invalid_rom("NSFe playlist is too long."))?;
        header.starting_song = 1;
    } else if !(1..=header.total_songs).contains(&header.starting_song) {
        header.starting_song = 1;
    }
    Ok((header, data))
}

fn parse_chunks<'a>(
    mut input: &'a [u8],
    h: &mut NsfHeader,
    standalone: bool,
) -> EmuResult<Option<&'a [u8]>> {
    let legacy = standalone && legacy_order(input);
    let mut info = !standalone;
    let mut data = None;
    let mut end = false;
    let mut mandatory = Vec::new();
    while !input.is_empty() {
        let (key, bytes) = chunk(&mut input, legacy)?;
        if key[0].is_ascii_uppercase() {
            if !standalone && matches!(&key, b"INFO" | b"BANK" | b"DATA" | b"NSF2") {
                return Err(EmuError::invalid_rom(
                    "NSF metadata cannot redefine program data.",
                ));
            }
            if mandatory.contains(&key) {
                return Err(EmuError::invalid_rom("Duplicate mandatory NSFe chunk."));
            }
            mandatory.push(key);
        }
        let meta = &mut h.metadata;
        match &key {
            b"INFO" => {
                if bytes.len() < 9 && !(legacy && bytes.len() == 8) {
                    return Err(EmuError::invalid_rom("NSFe: incomplete INFO."));
                }
                h.load_addr = word(bytes, 0);
                h.init_addr = word(bytes, 2);
                h.play_addr = word(bytes, 4);
                h.region = i32::from(bytes[6]);
                h.chips = bytes[7];
                h.total_songs = i32::from(bytes.get(8).copied().unwrap_or(1));
                if h.total_songs == 0 {
                    return Err(EmuError::invalid_rom("NSFe: no tracks."));
                }
                h.starting_song = 1 + i32::from(bytes.get(9).copied().unwrap_or(0));
                info = true;
            }
            b"DATA" if info => data = Some(bytes),
            b"DATA" => return Err(EmuError::invalid_rom("NSFe: DATA must follow INFO.")),
            b"NEND" => {
                end = true;
                break;
            }
            b"BANK" => {
                let n = bytes.len().min(8);
                h.banks[..n].copy_from_slice(&bytes[..n]);
                h.banked = !legacy || h.banks.iter().any(|&b| b != 0);
            }
            b"RATE" if bytes.len() >= 2 => {
                h.ntsc_speed = word(bytes, 0);
                if bytes.len() >= 4 {
                    h.pal_speed = word(bytes, 2);
                }
                if bytes.len() >= 6 {
                    h.dendy_speed = word(bytes, 4);
                }
            }
            b"NSF2" if !bytes.is_empty() => {
                h.version = 2;
                h.features = check_features(bytes[0])?;
            }
            b"VRC7" if matches!(bytes.len(), 1 | 129 | 153) && bytes[0] <= 1 => {
                meta.ym2413 = bytes[0] == 1;
                meta.patches = bytes[1..].to_vec();
            }
            b"regn" if !bytes.is_empty() => {
                meta.regions = bytes[0] & 7;
                meta.preferred_region = bytes
                    .get(1)
                    .copied()
                    .filter(|&v| v <= 2 && meta.regions & (1 << v) != 0);
            }
            b"mixe" => {
                for entry in bytes.chunks_exact(3) {
                    if let Some(level) = meta.mix_millibels.get_mut(usize::from(entry[0])) {
                        *level = Some(i16::from_le_bytes([entry[1], entry[2]]));
                    }
                }
            }
            b"auth" => {
                let mut fields = bytes.split(|&b| b == 0).map(string);
                for dst in [
                    &mut h.title,
                    &mut h.artist,
                    &mut h.copyright,
                    &mut meta.ripper,
                ] {
                    if let Some(s) = fields.next() {
                        *dst = s;
                    }
                }
            }
            b"titl" => h.title = string(bytes),
            b"text" => meta.text = string(bytes),
            b"psfx" => meta.sound_effects = bytes.to_vec(),
            b"plst" => {
                if legacy {
                    h.total_songs = h
                        .total_songs
                        .max(bytes.iter().copied().max().map_or(1, |n| i32::from(n) + 1));
                }
                meta.playlist = bytes.to_vec();
            }
            b"time" | b"fade" | b"tlbl" | b"taut" => {
                // No file-controlled allocation beyond the byte-sized track count.
                meta.tracks.resize_with(256, NsfTrack::default);
                if matches!(&key, b"time" | b"fade") {
                    for (track, field) in meta.tracks.iter_mut().zip(bytes.chunks_exact(4)) {
                        let v = u32::try_from(i32::from_le_bytes(field.try_into().unwrap())).ok();
                        if &key == b"time" {
                            track.time_ms = v;
                        } else {
                            track.fade_ms = v;
                        }
                    }
                } else {
                    for (track, field) in meta.tracks.iter_mut().zip(bytes.split(|&b| b == 0)) {
                        if &key == b"tlbl" {
                            track.label = string(field);
                        } else {
                            track.author = string(field);
                        }
                    }
                }
            }
            _ if key[0].is_ascii_uppercase() => {
                return Err(EmuError::invalid_rom(format!(
                    "Unsupported or invalid NSFe chunk: {}.",
                    String::from_utf8_lossy(&key)
                )));
            }
            _ => {}
        }
    }
    if (standalone || h.features & 0x80 != 0) && !end {
        return Err(EmuError::invalid_rom("NSFe: missing NEND."));
    }
    Ok(data)
}

/// Convert a container to NSF2 while preserving its UTF-8 metadata and playlist.
pub fn nsfe_to_nsf(file: &[u8]) -> EmuResult<Vec<u8>> {
    let (h, data) = parse(file)?;
    let mut input = file
        .strip_prefix(b"NSFE")
        .ok_or_else(|| EmuError::invalid_rom("Not an NSFe container."))?;
    if data.len() > 0xffffff {
        return Err(EmuError::invalid_rom(
            "Program exceeds the NSF2 length field.",
        ));
    }
    let mut out = vec![0; 128];
    out[..5].copy_from_slice(b"NESM\x1a");
    out[5] = 2;
    out[6] = h.metadata.tracks.len().min(255) as u8;
    out[7] = h.physical_track(h.starting_song).saturating_add(1);
    for (i, value) in [
        (8, h.load_addr),
        (10, h.init_addr),
        (12, h.play_addr),
        (110, h.ntsc_speed),
        (120, h.pal_speed),
    ] {
        out[i..i + 2].copy_from_slice(&value.to_le_bytes());
    }
    for (i, value) in [(14, &h.title), (46, &h.artist), (78, &h.copyright)] {
        let len = value.len().min(32);
        out[i..i + len].copy_from_slice(&value.as_bytes()[..len]);
    }
    out[112..120].copy_from_slice(&h.banks);
    out[122] = h.region as u8;
    out[123] = h.chips;
    out[124] = h.features;
    out[125..128].copy_from_slice(&(data.len() as u32).to_le_bytes()[..3]);
    out.extend_from_slice(data);
    let legacy = legacy_order(input);
    while !input.is_empty() {
        let (tag, bytes) = chunk(&mut input, legacy)?;
        if matches!(&tag, b"INFO" | b"BANK" | b"NSF2" | b"DATA") {
            continue;
        }
        if matches!(&tag, b"VRC7" | b"RATE") {
            out[124] |= 0x80;
        }
        out.extend((bytes.len() as u32).to_le_bytes());
        out.extend(tag);
        out.extend(bytes);
        if &tag == b"NEND" {
            break;
        }
    }
    Ok(out)
}
