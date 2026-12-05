//! Study Box cassette (`.studybox` / STBX v1) decoding.
//!
//! Parses the STBX container into page ranges plus a decoded mono PCM WAV
//! track, and keeps a SHA-256 fingerprint of the whole file for save-state
//! matching.

use sha2::{Digest, Sha256};

use crate::error::{EmuError, EmuResult};

/// One cassette page: a lead-in point, the audio sample offset where the page
/// data starts, and the raw page payload.
#[derive(Clone, Debug)]
pub struct StudyBoxPage {
    pub lead_in_offset: u32,
    pub audio_offset: u32,
    pub data: Vec<u8>,
}

/// Decoded Study Box cassette. Offsets are mono audio samples.
#[derive(Clone, Debug)]
pub struct StudyBoxTape {
    pub pages: Vec<StudyBoxPage>,
    pub audio: Vec<f32>,
    pub sample_rate: i32,
    /// Uppercase hex SHA-256 of the source file.
    pub fingerprint: String,
    pub path: String,
}

impl StudyBoxTape {
    /// Loads and decodes a cassette file.
    pub fn load(path: &std::path::Path) -> EmuResult<Self> {
        let data = std::fs::read(path)?;
        Self::parse(&data, &path.to_string_lossy())
    }

    /// Decodes an in-memory cassette image.
    pub fn parse(file: &[u8], path: &str) -> EmuResult<Self> {
        if file.len() < 12 || &file[0..4] != b"STBX" || u32_at(file, 4) != 4 || u32_at(file, 8) != 0x100 {
            return Err(EmuError::invalid_rom(
                "Expected a Study Box STBX version 1.0 cassette.",
            ));
        }

        let mut pages: Vec<StudyBoxPage> = Vec::new();
        let mut audio: Option<Vec<f32>> = None;
        let mut rate = 0i32;
        let mut pos = 12usize;
        while pos < file.len() {
            if file.len() - pos < 8 {
                return Err(EmuError::invalid_rom("Truncated Study Box chunk header."));
            }
            let tag = &file[pos..pos + 4];
            let size = u32_at(file, pos + 4) as usize;
            pos += 8;
            if size > file.len() - pos {
                return Err(EmuError::invalid_rom("Truncated Study Box chunk."));
            }
            let chunk = &file[pos..pos + size];
            if tag == b"PAGE" {
                if audio.is_some() || chunk.len() < 14 {
                    return Err(EmuError::invalid_rom("Invalid Study Box PAGE chunk."));
                }
                let lead = u32_at(chunk, 0);
                let start = u32_at(chunk, 4);
                if start < lead || pages.last().is_some_and(|p| lead < p.audio_offset) {
                    return Err(EmuError::invalid_rom(
                        "Study Box page offsets must be in tape order.",
                    ));
                }
                pages.push(StudyBoxPage {
                    lead_in_offset: lead,
                    audio_offset: start,
                    data: chunk[8..].to_vec(),
                });
            } else if tag == b"AUDI" {
                if audio.is_some() || pages.is_empty() || chunk.len() < 4 {
                    return Err(EmuError::invalid_rom("Invalid Study Box AUDI chunk."));
                }
                if u32_at(chunk, 0) != 0 {
                    return Err(EmuError::Unsupported(
                        "Study Box currently supports embedded PCM WAV audio only (AUDI type 0)."
                            .to_string(),
                    ));
                }
                let (samples, sample_rate) = read_wav(&chunk[4..])?;
                audio = Some(samples);
                rate = sample_rate;
            }
            // Unknown extension chunks are skipped using their declared size.
            pos += size;
        }

        let audio = audio.ok_or_else(|| {
            EmuError::invalid_rom("Study Box cassette needs PAGE and AUDI chunks.")
        })?;
        if pages.is_empty() {
            return Err(EmuError::invalid_rom(
                "Study Box cassette needs PAGE and AUDI chunks.",
            ));
        }
        if pages.iter().any(|p| p.audio_offset as usize >= audio.len()) {
            return Err(EmuError::invalid_rom(
                "Study Box page points outside its audio track.",
            ));
        }

        let digest = Sha256::digest(file);
        let mut fingerprint = String::with_capacity(64);
        for byte in digest {
            fingerprint.push_str(&format!("{byte:02X}"));
        }

        Ok(StudyBoxTape {
            pages,
            audio,
            sample_rate: rate,
            fingerprint,
            path: path.to_string(),
        })
    }
}

fn read_wav(wav: &[u8]) -> EmuResult<(Vec<f32>, i32)> {
    if wav.len() < 12 || &wav[0..4] != b"RIFF" || &wav[8..12] != b"WAVE" {
        return Err(EmuError::invalid_rom("Invalid Study Box WAV track."));
    }
    let riff_size = u32_at(wav, 4) as usize;
    if riff_size < 4 || riff_size > wav.len() - 8 {
        return Err(EmuError::invalid_rom("Truncated WAV RIFF chunk."));
    }
    let end = riff_size + 8;
    let mut rate = 0i32;
    let mut bits = 0usize;
    let mut align = 0usize;
    let mut pcm: &[u8] = &[];
    let mut have_format = false;
    let mut have_data = false;

    let mut pos = 12usize;
    while pos < end {
        if end - pos < 8 {
            return Err(EmuError::invalid_rom("Truncated WAV chunk header."));
        }
        let tag = &wav[pos..pos + 4];
        let size = u32_at(wav, pos + 4) as usize;
        pos += 8;
        if size > end - pos {
            return Err(EmuError::invalid_rom("Truncated WAV chunk."));
        }
        let chunk = &wav[pos..pos + size];
        if tag == b"fmt " {
            if have_format || chunk.len() < 16 {
                return Err(EmuError::invalid_rom("Invalid WAV format chunk."));
            }
            if u16_at(chunk, 0) != 1 || u16_at(chunk, 2) != 1 {
                return Err(EmuError::Unsupported(
                    "Study Box requires mono PCM WAV audio.".to_string(),
                ));
            }
            let sample_rate = u32_at(chunk, 4);
            align = u16_at(chunk, 12) as usize;
            bits = u16_at(chunk, 14) as usize;
            if sample_rate == 0
                || sample_rate > 384_000
                || !matches!(bits, 8 | 16 | 24 | 32)
                || align != bits / 8
            {
                return Err(EmuError::Unsupported(
                    "Unsupported Study Box PCM WAV format.".to_string(),
                ));
            }
            rate = sample_rate as i32;
            have_format = true;
        } else if tag == b"data" {
            if have_data {
                return Err(EmuError::invalid_rom("Duplicate WAV data chunk."));
            }
            pcm = chunk;
            have_data = true;
        }
        let next = pos + size + (size & 1);
        if next > end {
            return Err(EmuError::invalid_rom("Missing WAV chunk padding."));
        }
        pos = next;
    }

    if !have_format || !have_data || pcm.is_empty() || pcm.len() % align != 0 {
        return Err(EmuError::invalid_rom("Incomplete WAV PCM track."));
    }

    let mut samples = Vec::with_capacity(pcm.len() / align);
    for frame in pcm.chunks_exact(align) {
        samples.push(match bits {
            8 => (frame[0] as f32 - 128.0) / 128.0,
            16 => i16::from_le_bytes([frame[0], frame[1]]) as f32 / 32768.0,
            24 => {
                let raw = (frame[0] as i32) | ((frame[1] as i32) << 8) | ((frame[2] as i32) << 16);
                let signed = (raw << 8) >> 8;
                signed as f32 / 8_388_608.0
            }
            _ => i32::from_le_bytes([frame[0], frame[1], frame[2], frame[3]]) as f32
                / 2_147_483_648.0,
        });
    }
    Ok((samples, rate))
}

fn u32_at(data: &[u8], offset: usize) -> u32 {
    let mut bytes = [0u8; 4];
    let end = (offset + 4).min(data.len());
    bytes[..end.saturating_sub(offset)].copy_from_slice(&data[offset..end]);
    u32::from_le_bytes(bytes)
}

fn u16_at(data: &[u8], offset: usize) -> u16 {
    let mut bytes = [0u8; 2];
    let end = (offset + 2).min(data.len());
    bytes[..end.saturating_sub(offset)].copy_from_slice(&data[offset..end]);
    u16::from_le_bytes(bytes)
}
