use crate::native_ui::{h264, vfw};
use crate::wav_writer::AudioFormat;
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

#[path = "zmbv.rs"]
mod zmbv;

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub enum AviCodec {
    #[default]
    Zmbv,
    Rgb24,
    H264,
    /// Only a live recording holds the chosen compressor settings.
    Vfw(Option<vfw::Config>),
}

impl AviCodec {
    /// The desktop prefers the native encoder. Headless writers keep ZMBV.
    pub(crate) fn choices() -> &'static [(&'static str, Self)] {
        static CODECS: [(&str, AviCodec); 3] = [
            if h264::AVAILABLE {
                ("VideoToolbox", AviCodec::H264)
            } else {
                ("VFW", AviCodec::Vfw(None))
            },
            ("ZMBV", AviCodec::Zmbv),
            ("RGB24", AviCodec::Rgb24),
        ];
        &CODECS[usize::from(!vfw::AVAILABLE && !h264::AVAILABLE)..]
    }

    pub(crate) fn config_index(config: &crate::config::Config) -> usize {
        let value = config.text("RecordCodec", "");
        Self::choices()
            .iter()
            .position(|(key, _)| value.eq_ignore_ascii_case(key))
            .unwrap_or(0)
    }

    pub fn from_config(config: &crate::config::Config) -> Self {
        Self::choices()[Self::config_index(config)].1.clone()
    }
}

const OFS_RIFF_SIZE: u64 = 4;
const OFS_AVIH_TOTAL_FRAMES: u64 = 48;
const OFS_STRH_LENGTH: u64 = 140;
const VIDEO_HEADER_SIZE: usize = 212; // RIFF + hdrl through the video strl
const AUDIO_LIST_SIZE: usize = 100; // LIST strl with a 56-byte strh and 16-byte PCM strf

// Keep the fractional console frame rate. Rounding NTSC to 60 Hz would
// introduce several seconds of drift per hour against the native PCM clock.
fn video_timebase(fps: f64) -> (u32, u32) {
    let scale = if fps.fract() == 0.0 { 1 } else { 1_000_000 };
    ((fps * f64::from(scale)).round() as u32, scale)
}

fn pcm_header(h: &mut Vec<u8>, format: AudioFormat, fps: f64) -> usize {
    let start = h.len();
    let align = format.channels * 2;
    let bytes_per_sec = format.rate * u32::from(align);
    h.extend_from_slice(b"LIST");
    h.extend_from_slice(&(AUDIO_LIST_SIZE as u32 - 8).to_le_bytes());
    h.extend_from_slice(b"strlstrh");
    h.extend_from_slice(&56u32.to_le_bytes());
    h.extend_from_slice(b"auds");
    h.extend_from_slice(&[0; 16]); // handler, flags, priority, language and initial frames
    h.extend_from_slice(&u32::from(align).to_le_bytes());
    h.extend_from_slice(&bytes_per_sec.to_le_bytes());
    h.extend_from_slice(&0u32.to_le_bytes());
    let length_pos = h.len();
    h.extend_from_slice(&0u32.to_le_bytes()); // number of interleaved sample frames
    let buffer = (f64::from(format.rate) / fps).ceil() as u32 * u32::from(align);
    h.extend_from_slice(&buffer.to_le_bytes());
    h.extend_from_slice(&u32::MAX.to_le_bytes());
    h.extend_from_slice(&u32::from(align).to_le_bytes());
    h.extend_from_slice(&[0; 8]);
    h.extend_from_slice(b"strf");
    h.extend_from_slice(&16u32.to_le_bytes());
    h.extend_from_slice(&1u16.to_le_bytes()); // WAVE_FORMAT_PCM
    h.extend_from_slice(&format.channels.to_le_bytes());
    h.extend_from_slice(&format.rate.to_le_bytes());
    h.extend_from_slice(&bytes_per_sec.to_le_bytes());
    h.extend_from_slice(&align.to_le_bytes());
    h.extend_from_slice(&16u16.to_le_bytes());
    debug_assert_eq!(h.len() - start, AUDIO_LIST_SIZE);
    length_pos
}

/// Default 3.8 GB safety split threshold below the 4 GiB RIFF limit.
pub const DEFAULT_MAX_VOLUME_BYTES: u64 = 3_800_000_000;

#[derive(Debug, Clone)]
pub struct AviVolumeMeta {
    pub path: PathBuf,
    pub first_seq: u64,
    pub last_seq: u64,
    pub frame_count: u32,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub file_bytes: u64,
}

#[derive(Debug, Clone)]
pub struct RiffAudit {
    pub codec: AviCodec,
    pub file_size: u64,
    pub riff_declared_size: u32,
    pub hdrl_size: u32,
    pub strl_size: u32,
    pub avih_total_frames: u32,
    pub strh_length_at_140: u32,
    pub strf_chunk_size: u32,
    pub bi_size: u32,
    pub width: u32,
    pub height: u32,
    pub audio: Option<AudioFormat>,
    pub audio_frames: u32,
    pub movi_start: u64,
    pub movi_list_size: u32,
    pub idx1_size: u32,
    pub decoded_chunk_count: u32,
}

struct IndexEntry {
    id: [u8; 4],
    offset: u32,
    size: u32,
    key: bool,
}

enum VideoEncoder {
    Rgb24,
    Zmbv(Box<zmbv::Encoder>),
    H264(h264::Encoder),
    Vfw(vfw::Encoder),
}

/// One RIFF volume. Compression state and the seek index restart together.
pub struct StandardAviWriter {
    file: File,
    path: PathBuf,
    width: u32,
    height: u32,
    fps: f64,
    audio: Option<AudioFormat>,
    audio_frames: u32,
    audio_length_pos: Option<u64>,
    pcm: Vec<u8>,
    header_size: u64,
    frame_bytes: u32,
    encoder: VideoEncoder,
    index: Vec<IndexEntry>,
    movi_bytes: u64,
    bgr: Vec<u8>,
    finished: bool,
}

impl StandardAviWriter {
    pub fn create(path: &Path, width: u32, height: u32, fps: u32) -> Result<Self, String> {
        Self::with_codec(path, width, height, fps, AviCodec::default())
    }

    pub fn with_codec(
        path: &Path,
        width: u32,
        height: u32,
        fps: u32,
        codec: AviCodec,
    ) -> Result<Self, String> {
        Self::open(path, width, height, f64::from(fps.max(1)), None, &codec)
    }

    fn open(
        path: &Path,
        width: u32,
        height: u32,
        fps: f64,
        audio: Option<AudioFormat>,
        codec: &AviCodec,
    ) -> Result<Self, String> {
        if !(1.0..=1000.0).contains(&fps) {
            return Err("Invalid AVI frame rate".into());
        }
        if let Some(format) = audio {
            if !(1..=2).contains(&format.channels) || !(8_000..=192_000).contains(&format.rate) {
                return Err("Unsupported AVI audio format".into());
            }
        }
        if width == 0 || height == 0 {
            return Err("Empty AVI dimensions".into());
        }
        let rgba_bytes = width
            .checked_mul(height)
            .and_then(|n| n.checked_mul(4))
            .ok_or("AVI frame size overflow")?;
        let frame_bytes = match codec {
            AviCodec::Rgb24 | AviCodec::Vfw(_) | AviCodec::H264 => {
                (width * 3).next_multiple_of(4) * height
            }
            AviCodec::Zmbv => rgba_bytes,
        };
        // Negotiate the output format before opening the destination for writing.
        let (rate, scale) = video_timebase(fps);
        let encoder = match codec {
            AviCodec::H264 => VideoEncoder::H264(h264::Encoder::new(width, height, rate, scale)?),
            AviCodec::Vfw(Some(config)) => {
                VideoEncoder::Vfw(vfw::Encoder::new(config, width, height, rate, scale)?)
            }
            AviCodec::Vfw(None) => return Err("No VFW compressor selected".into()),
            AviCodec::Rgb24 => VideoEncoder::Rgb24,
            AviCodec::Zmbv => VideoEncoder::Zmbv(Box::new(zmbv::Encoder::new())),
        };
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| format!("create avi parent dir {parent:?}: {e}"))?;
            }
        }
        let file = File::create(path).map_err(|e| format!("create avi {path:?}: {e}"))?;

        let mut writer = Self {
            file,
            path: path.to_path_buf(),
            width,
            height,
            fps,
            audio,
            audio_frames: 0,
            audio_length_pos: None,
            pcm: Vec::new(),
            header_size: 0,
            frame_bytes,
            encoder,
            index: Vec::new(),
            movi_bytes: 0,
            bgr: Vec::new(),
            finished: false,
        };
        writer.write_header()?;
        Ok(writer)
    }

    fn write_header(&mut self) -> Result<(), String> {
        let compressed = !matches!(self.encoder, VideoEncoder::Rgb24);
        let (handler, buffer_size) = match &self.encoder {
            VideoEncoder::Vfw(encoder) => (encoder.handler(), encoder.max_frame_bytes()),
            VideoEncoder::H264(_) => (*b"H264", self.frame_bytes),
            VideoEncoder::Zmbv(_) => (*b"ZMBV", self.frame_bytes),
            VideoEncoder::Rgb24 => (*b"DIB ", self.frame_bytes),
        };
        let sample_size = if compressed { 0 } else { self.frame_bytes };
        let (rate, scale) = video_timebase(self.fps);
        let mut h = Vec::with_capacity(VIDEO_HEADER_SIZE + AUDIO_LIST_SIZE + 12);
        h.extend_from_slice(b"RIFF");
        h.extend_from_slice(&0u32.to_le_bytes()); // offset 4: patched on finish
        h.extend_from_slice(b"AVI ");

        // offset 12: LIST 'hdrl'
        h.extend_from_slice(b"LIST");
        h.extend_from_slice(&0u32.to_le_bytes());
        h.extend_from_slice(b"hdrl");

        // offset 24: avih (56 bytes payload, offset 32..88)
        h.extend_from_slice(b"avih");
        h.extend_from_slice(&56u32.to_le_bytes());
        h.extend_from_slice(&((1_000_000.0 / self.fps).round() as u32).to_le_bytes()); // 32: dwMicroSecPerFrame
        let audio_bytes = self.audio.map_or(0, |a| a.rate * u32::from(a.channels) * 2);
        let max_bytes = (f64::from(buffer_size) * self.fps).ceil() as u32;
        h.extend_from_slice(&max_bytes.saturating_add(audio_bytes).to_le_bytes()); // 36: dwMaxBytesPerSec
        h.extend_from_slice(&0u32.to_le_bytes()); // 40: dwPaddingGranularity
        h.extend_from_slice(&0x10u32.to_le_bytes()); // 44: dwFlags (AVIF_HASINDEX)
        h.extend_from_slice(&0u32.to_le_bytes()); // 48: dwTotalFrames (patched)
        h.extend_from_slice(&0u32.to_le_bytes()); // 52: dwInitialFrames
        h.extend_from_slice(&(1 + u32::from(self.audio.is_some())).to_le_bytes()); // 56: dwStreams
        h.extend_from_slice(&buffer_size.to_le_bytes()); // 60: dwSuggestedBufferSize
        h.extend_from_slice(&self.width.to_le_bytes()); // 64: dwWidth
        h.extend_from_slice(&self.height.to_le_bytes()); // 68: dwHeight
        h.extend_from_slice(&[0u8; 16]); // 72..88: dwReserved[4]

        // Video strl includes codec-specific format bytes and RIFF padding.
        h.extend_from_slice(b"LIST");
        h.extend_from_slice(&0u32.to_le_bytes());
        h.extend_from_slice(b"strl");

        // offset 100: strh (56 bytes payload, offset 108..164)
        h.extend_from_slice(b"strh");
        h.extend_from_slice(&56u32.to_le_bytes());
        h.extend_from_slice(b"vids"); // 108: fccType
        h.extend_from_slice(&handler); // 112: fccHandler
        h.extend_from_slice(&0u32.to_le_bytes()); // 116: dwFlags
        h.extend_from_slice(&0u32.to_le_bytes()); // 120: wPriority + wLanguage
        h.extend_from_slice(&0u32.to_le_bytes()); // 124: dwInitialFrames
        h.extend_from_slice(&scale.to_le_bytes()); // 128: dwScale
        h.extend_from_slice(&rate.to_le_bytes()); // 132: dwRate
        h.extend_from_slice(&0u32.to_le_bytes()); // 136: dwStart
        h.extend_from_slice(&0u32.to_le_bytes()); // 140: dwLength (patched at standard offset 140)
        h.extend_from_slice(&buffer_size.to_le_bytes()); // 144: dwSuggestedBufferSize
        h.extend_from_slice(&0xFFFF_FFFFu32.to_le_bytes()); // 148: dwQuality
        h.extend_from_slice(&sample_size.to_le_bytes()); // 152: dwSampleSize
        h.extend_from_slice(&0i16.to_le_bytes()); // 156: rcFrame.left
        h.extend_from_slice(&0i16.to_le_bytes()); // 158: rcFrame.top
        h.extend_from_slice(&(self.width as i16).to_le_bytes()); // 160: rcFrame.right
        h.extend_from_slice(&(self.height as i16).to_le_bytes()); // 162: rcFrame.bottom

        h.extend_from_slice(b"strf");
        if let VideoEncoder::Vfw(encoder) = &self.encoder {
            let format = encoder.format();
            h.extend_from_slice(&(format.len() as u32).to_le_bytes());
            h.extend_from_slice(format);
            if format.len() % 2 != 0 {
                h.push(0);
            }
        } else {
            h.extend_from_slice(&40u32.to_le_bytes());
            h.extend_from_slice(&40u32.to_le_bytes()); // 172: biSize
            h.extend_from_slice(&(self.width as i32).to_le_bytes()); // 176: biWidth
            h.extend_from_slice(&(self.height as i32).to_le_bytes()); // 180: biHeight
            h.extend_from_slice(&1u16.to_le_bytes()); // 184: biPlanes
            let bits = if matches!(self.encoder, VideoEncoder::Zmbv(_)) {
                32u16
            } else {
                24
            };
            h.extend_from_slice(&bits.to_le_bytes());
            h.extend_from_slice(if compressed { &handler } else { &[0; 4] }); // BI_RGB
            h.extend_from_slice(&self.frame_bytes.to_le_bytes()); // 192: biSizeImage
            h.extend_from_slice(&[0u8; 16]); // 196..212: XPels, YPels, ClrUsed, ClrImportant

            debug_assert_eq!(h.len(), VIDEO_HEADER_SIZE);
        }
        let video_list_size = h.len() as u32 - 96;
        h[92..96].copy_from_slice(&video_list_size.to_le_bytes());
        if let Some(audio) = self.audio {
            self.audio_length_pos = Some(pcm_header(&mut h, audio, self.fps) as u64);
        }
        let hdrl_size = h.len() as u32 - 20;
        h[16..20].copy_from_slice(&hdrl_size.to_le_bytes());
        h.extend_from_slice(b"LIST");
        h.extend_from_slice(&0u32.to_le_bytes());
        h.extend_from_slice(b"movi");
        self.header_size = h.len() as u64;
        self.file
            .write_all(&h)
            .map_err(|e| format!("write avi header: {e}"))?;
        Ok(())
    }

    /// Exact for RGB24. For ZMBV the next packet is estimated at its uncompressed
    /// size. Volume rotation always uses the actual encoded length.
    pub fn predicted_total_bytes_after_next_frame(&self) -> u64 {
        self.size_before_next_payload(0) + u64::from(self.frame_bytes)
    }

    // Budget the entire pair including both index records before accepting
    // either packet. A volume boundary can never separate a frame from its PCM.
    fn size_before_next_payload(&self, pcm_bytes: u64) -> u64 {
        let entries = self.index.len() as u64 + 1 + u64::from(self.audio.is_some());
        let audio = if self.audio.is_some() {
            8 + pcm_bytes
        } else {
            0
        };
        self.header_size + self.movi_bytes + 8 + audio + 8 + 16 * entries
    }

    pub fn write_rgba_top_down(&mut self, rgba: &[u8]) -> Result<(), String> {
        self.write_if_fits(rgba, &[], u32::MAX as u64)?
            .then_some(())
            .ok_or_else(|| "AVI volume exceeded RIFF size limit".into())
    }

    /// A rejected packet advances the compressor. Close this volume and re-encode
    /// that frame as a keyframe in a fresh writer.
    fn write_if_fits(&mut self, rgba: &[u8], samples: &[i16], limit: u64) -> Result<bool, String> {
        if self.finished {
            return Err("Cannot append to a finalized AVI volume".into());
        }
        let w = self.width as usize;
        let h = self.height as usize;
        let rgba = rgba
            .get(..w * h * 4)
            .ok_or("RGBA frame shorter than expected dimensions")?;
        let frames = self.frames();
        let added = match self.audio {
            Some(format) if samples.len() % usize::from(format.channels) == 0 => {
                samples.len() / usize::from(format.channels)
            }
            Some(_) => return Err("Incomplete AVI audio sample frame".into()),
            None if samples.is_empty() => 0,
            None => return Err("Unexpected samples for video-only AVI".into()),
        };
        let pcm_bytes = u32::try_from(std::mem::size_of_val(samples))
            .map_err(|_| "AVI PCM packet too large")?;
        let base_bytes = self.size_before_next_payload(u64::from(pcm_bytes));
        let (payload, key) = if let VideoEncoder::H264(encoder) = &mut self.encoder {
            encoder.encode(rgba)?
        } else if let VideoEncoder::Zmbv(encoder) = &mut self.encoder {
            let key = frames % (self.fps * 2.0).round() as u32 == 0;
            let packet = encoder
                .encode(rgba, w, key)
                .map_err(|e| format!("encode ZMBV: {e}"))?;
            (packet, key)
        } else {
            let stride = (w * 3).next_multiple_of(4);
            self.bgr.resize(self.frame_bytes as usize, 0);
            for (src, dst) in rgba
                .chunks_exact(w * 4)
                .rev()
                .zip(self.bgr.chunks_exact_mut(stride))
            {
                for (pixel, bgr) in src.chunks_exact(4).zip(dst.chunks_exact_mut(3)) {
                    bgr.copy_from_slice(&[pixel[2], pixel[1], pixel[0]]);
                }
            }
            if let VideoEncoder::Vfw(encoder) = &mut self.encoder {
                encoder.encode(&self.bgr)?
            } else {
                (self.bgr.as_slice(), true)
            }
        };
        let size = u32::try_from(payload.len()).map_err(|_| "AVI packet too large")?;
        let padded_bytes = u64::from(size).next_multiple_of(2);
        let total = base_bytes + padded_bytes;
        if frames > 0 && total > limit {
            return Ok(false);
        }
        if total > u32::MAX as u64 {
            return Err("AVI frame exceeds RIFF size limit".into());
        }
        let video_offset = 4 + self.movi_bytes;
        let video_bytes = 8 + padded_bytes;
        self.file
            .write_all(b"00dc")
            .and_then(|_| self.file.write_all(&size.to_le_bytes()))
            .and_then(|_| self.file.write_all(payload))
            .and_then(|_| self.file.write_all(&[0][..(size & 1) as usize]))
            .map_err(|e| format!("write AVI video packet: {e}"))?;
        if self.audio.is_some() {
            self.pcm.clear();
            self.pcm
                .extend(samples.iter().flat_map(|s| s.to_le_bytes()));
            self.file
                .write_all(b"01wb")
                .and_then(|_| self.file.write_all(&pcm_bytes.to_le_bytes()))
                .and_then(|_| self.file.write_all(&self.pcm))
                .map_err(|e| format!("write AVI audio packet: {e}"))?;
        }
        self.index.push(IndexEntry {
            id: *b"00dc",
            offset: video_offset as u32,
            size,
            key,
        });
        self.movi_bytes += video_bytes;
        if self.audio.is_some() {
            self.index.push(IndexEntry {
                id: *b"01wb",
                offset: (4 + self.movi_bytes) as u32,
                size: pcm_bytes,
                key: true,
            });
            self.audio_frames += added as u32;
            self.movi_bytes += 8 + u64::from(pcm_bytes);
        }
        Ok(true)
    }

    pub fn finish(&mut self) -> Result<u64, String> {
        if self.finished {
            return self
                .file
                .metadata()
                .map(|m| m.len())
                .map_err(|e| format!("avi metadata: {e}"));
        }
        self.finished = true;

        let frames = self.frames();
        // On an interrupted write discard any incomplete pair before closing.
        let end = self.header_size + self.movi_bytes;
        self.file
            .seek(SeekFrom::Start(end))
            .and_then(|_| self.file.set_len(end))
            .map_err(|e| format!("finalize AVI packets: {e}"))?;
        self.file
            .write_all(b"idx1")
            .and_then(|_| {
                self.file
                    .write_all(&(16 * self.index.len() as u32).to_le_bytes())
            })
            .map_err(|e| format!("write idx1 header: {e}"))?;
        for entry in &self.index {
            let mut rec = [0u8; 16];
            rec[0..4].copy_from_slice(&entry.id);
            rec[4] = if entry.key { 0x10 } else { 0 }; // AVIIF_KEYFRAME
            rec[8..12].copy_from_slice(&entry.offset.to_le_bytes());
            rec[12..16].copy_from_slice(&entry.size.to_le_bytes());
            self.file
                .write_all(&rec)
                .map_err(|e| format!("write idx1 entry: {e}"))?;
        }

        let file_size = self
            .file
            .stream_position()
            .map_err(|e| format!("avi final tell: {e}"))?;
        let riff_size = u32::try_from(file_size - 8)
            .map_err(|_| "AVI volume exceeded 4 GiB RIFF u32 limit".to_string())?;
        let movi_size = (4 + self.movi_bytes) as u32;
        if let Some(pos) = self.audio_length_pos {
            self.file
                .seek(SeekFrom::Start(pos))
                .and_then(|_| self.file.write_all(&self.audio_frames.to_le_bytes()))
                .map_err(|e| format!("patch AVI audio length: {e}"))?;
        }

        self.file
            .seek(SeekFrom::Start(OFS_RIFF_SIZE))
            .and_then(|_| self.file.write_all(&riff_size.to_le_bytes()))
            .and_then(|_| self.file.seek(SeekFrom::Start(OFS_AVIH_TOTAL_FRAMES)))
            .and_then(|_| self.file.write_all(&frames.to_le_bytes()))
            .and_then(|_| self.file.seek(SeekFrom::Start(OFS_STRH_LENGTH)))
            .and_then(|_| self.file.write_all(&frames.to_le_bytes()))
            .and_then(|_| self.file.seek(SeekFrom::Start(self.header_size - 8)))
            .and_then(|_| self.file.write_all(&movi_size.to_le_bytes()))
            .and_then(|_| self.file.flush())
            .map_err(|e| format!("patch avi headers: {e}"))?;
        Ok(file_size)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn frames(&self) -> u32 {
        self.index.len() as u32 / (1 + u32::from(self.audio.is_some()))
    }
}

impl Drop for StandardAviWriter {
    fn drop(&mut self) {
        let _ = self.finish();
    }
}

/// Multi-volume AVI recorder guaranteeing `u64` container budget < 4 GiB, monotonic volume
/// naming without overwriting existing files, and zero empty trailing volumes.
pub struct SplitAviRecorder {
    base_path: PathBuf,
    codec: AviCodec,
    width: u32,
    height: u32,
    fps: f64,
    audio: Option<AudioFormat>,
    max_volume_bytes: u64,
    next_part_num: u32,
    current_writer: Option<StandardAviWriter>,
    current_first_seq: u64,
    current_last_seq: u64,
    closed_volumes: Vec<AviVolumeMeta>,
}

impl SplitAviRecorder {
    pub fn new(
        base_path: &Path,
        width: u32,
        height: u32,
        fps: u32,
        max_volume_bytes: u64,
    ) -> Result<Self, String> {
        Self::with_codec(
            base_path,
            width,
            height,
            f64::from(fps),
            max_volume_bytes,
            None,
            AviCodec::default(),
        )
    }

    pub fn with_codec(
        base_path: &Path,
        width: u32,
        height: u32,
        fps: f64,
        max_volume_bytes: u64,
        audio: Option<AudioFormat>,
        codec: AviCodec,
    ) -> Result<Self, String> {
        let first = StandardAviWriter::open(base_path, width, height, fps, audio, &codec)?;
        Ok(Self {
            base_path: base_path.to_path_buf(),
            codec,
            width,
            height,
            fps,
            audio,
            max_volume_bytes: max_volume_bytes.min(u32::MAX as u64),
            next_part_num: 2,
            current_writer: Some(first),
            current_first_seq: 0,
            current_last_seq: 0,
            closed_volumes: Vec::new(),
        })
    }

    fn next_available_part_path(&mut self) -> Result<PathBuf, String> {
        let parent = self
            .base_path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_default();
        let stem = self
            .base_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("capture");
        let ext = self
            .base_path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("avi");

        loop {
            let part = self.next_part_num;
            self.next_part_num += 1;
            let candidate = parent.join(format!("{stem}_part{part:03}.{ext}"));
            // Never overwrite an existing file on disk.
            match OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&candidate)
            {
                Ok(_empty_placeholder) => {
                    return Ok(candidate);
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => {
                    return Err(format!(
                        "Failed reserving next AVI split volume {}: {e}",
                        candidate.display()
                    ));
                }
            }
        }
    }

    fn close_active_volume(&mut self) -> Result<(), String> {
        let Some(mut writer) = self.current_writer.take() else {
            return Ok(());
        };
        if writer.frames() == 0 {
            let p = writer.path().to_path_buf();
            drop(writer);
            let _ = std::fs::remove_file(p);
            return Ok(());
        }
        let file_bytes = writer.finish()?;
        self.closed_volumes.push(AviVolumeMeta {
            path: writer.path().to_path_buf(),
            first_seq: self.current_first_seq,
            last_seq: self.current_last_seq,
            frame_count: writer.frames(),
            width: self.width,
            height: self.height,
            fps: self.fps.round() as u32,
            file_bytes,
        });
        Ok(())
    }

    pub fn write_frame(
        &mut self,
        frame_seq: u64,
        (width, height): (u32, u32),
        rgba: &[u8],
    ) -> Result<(), String> {
        self.write_frame_with_audio(frame_seq, (width, height), rgba, &[], self.fps)
    }

    pub fn write_frame_with_audio(
        &mut self,
        frame_seq: u64,
        (width, height): (u32, u32),
        rgba: &[u8],
        pcm: &[i16],
        fps: f64,
    ) -> Result<(), String> {
        let writer = self.current_writer.as_mut().ok_or("No active AVI writer")?;
        let empty = writer.frames() == 0;
        let format_changed = (self.width, self.height, self.fps) != (width, height, fps);
        if format_changed || !writer.write_if_fits(rgba, pcm, self.max_volume_bytes)? {
            self.close_active_volume()?;
            // The first frame may already have changed size while the writer was starting.
            let next_path = if empty {
                self.base_path.clone()
            } else {
                self.next_available_part_path()?
            };
            let next =
                StandardAviWriter::open(&next_path, width, height, fps, self.audio, &self.codec);
            // A driver may reject a new resolution. Remove only the placeholder
            // just reserved for this part, never an existing recording.
            if next.is_err() && !empty {
                let _ = std::fs::remove_file(&next_path);
            }
            let next = self.current_writer.insert(next?);
            next.write_if_fits(rgba, pcm, self.max_volume_bytes)?;
            self.width = width;
            self.height = height;
            self.fps = fps;
            self.current_first_seq = frame_seq;
        } else if empty {
            self.current_first_seq = frame_seq;
        }
        self.current_last_seq = frame_seq;
        Ok(())
    }

    pub fn finish(mut self) -> Result<Vec<AviVolumeMeta>, String> {
        self.close_active_volume()?;
        Ok(std::mem::take(&mut self.closed_volumes))
    }
}

impl Drop for SplitAviRecorder {
    fn drop(&mut self) {
        // Also clean up an empty volume if a compressor cannot emit frame one.
        let _ = self.close_active_volume();
    }
}

// Walk Annex B NAL headers up to the first slice, without allocating a buffer
// based on an untrusted chunk size. A seekable IDR needs both parameter sets.
fn h264_keyframe(file: &mut File, size: u32) -> Result<bool, String> {
    let mut prefix = u32::MAX;
    let (mut sps, mut pps) = (false, false);
    for byte in std::io::BufReader::new(file.take(u64::from(size))).bytes() {
        let byte = byte.map_err(|e| e.to_string())?;
        if prefix == 1 {
            match byte & 0x1f {
                7 => sps = true,
                8 => pps = true,
                5 if sps && pps => return Ok(true),
                1 => return Ok(false),
                5 => break,
                _ => {}
            }
        }
        prefix = (prefix << 8) | u32::from(byte);
    }
    Err("Missing H.264 slice or decoder parameters".into())
}

/// Check stream metadata, interleaving and every index record against its packet.
pub fn strict_verify_avi_riff(path: &Path) -> Result<RiffAudit, String> {
    let mut file =
        File::open(path).map_err(|e| format!("open {} for RIFF audit: {e}", path.display()))?;
    let file_size = file
        .metadata()
        .map_err(|e| format!("stat {}: {e}", path.display()))?
        .len();
    if file_size < VIDEO_HEADER_SIZE as u64 + 12 {
        return Err(format!("AVI too small ({file_size} bytes)"));
    }

    let mut hdr = [0u8; VIDEO_HEADER_SIZE];
    file.read_exact(&mut hdr)
        .map_err(|e| format!("read AVI header: {e}"))?;

    let u32_at = |buf: &[u8], off: usize| -> u32 {
        u32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]])
    };
    let u16_at = |buf: &[u8], off: usize| -> u16 { u16::from_le_bytes([buf[off], buf[off + 1]]) };

    if &hdr[0..4] != b"RIFF" || &hdr[8..12] != b"AVI " {
        return Err("Invalid RIFF/AVI signature".to_string());
    }
    let riff_declared_size = u32_at(&hdr, 4);
    if (riff_declared_size as u64) + 8 != file_size {
        return Err(format!(
            "RIFF size mismatch: declared+8={} actual={file_size}",
            riff_declared_size as u64 + 8
        ));
    }
    if &hdr[12..16] != b"LIST" || &hdr[20..24] != b"hdrl" {
        return Err("Missing LIST hdrl chunk".to_string());
    }
    let hdrl_size = u32_at(&hdr, 16);
    let streams = u32_at(&hdr, 56);
    if !matches!(streams, 1 | 2) || u32_at(&hdr, 128) == 0 || u32_at(&hdr, 132) == 0 {
        return Err("Invalid AVI stream count or video timebase".into());
    }
    if &hdr[24..28] != b"avih" || u32_at(&hdr, 28) != 56 {
        return Err("Invalid avih chunk header".to_string());
    }
    let avih_total_frames = u32_at(&hdr, OFS_AVIH_TOTAL_FRAMES as usize);
    let width = u32_at(&hdr, 64);
    let height = u32_at(&hdr, 68);

    if &hdr[88..92] != b"LIST" || &hdr[96..100] != b"strl" {
        return Err("Missing LIST strl chunk".to_string());
    }
    let strl_size = u32_at(&hdr, 92);
    if strl_size < 116 || &hdr[108..112] != b"vids" {
        return Err("Invalid video strl length".into());
    }
    if &hdr[100..104] != b"strh" || u32_at(&hdr, 104) != 56 {
        return Err("Invalid strh chunk header".to_string());
    }
    let strh_length_at_140 = u32_at(&hdr, OFS_STRH_LENGTH as usize);
    if strh_length_at_140 != avih_total_frames {
        return Err(format!(
            "strh.dwLength @140 ({strh_length_at_140}) != avih.dwTotalFrames ({avih_total_frames})"
        ));
    }
    if &hdr[164..168] != b"strf" {
        return Err("Missing strf chunk at expected offset 164".to_string());
    }
    let strf_chunk_size = u32_at(&hdr, 168);
    let bi_size = u32_at(&hdr, 172);
    let padded_format = u64::from(strf_chunk_size).next_multiple_of(2);
    if !(40..=strf_chunk_size).contains(&bi_size)
        || u64::from(strl_size) != 76 + padded_format
        || 172 + padded_format > file_size
    {
        return Err(format!(
            "strf size mismatch: chunk={strf_chunk_size}, biSize={bi_size}"
        ));
    }
    let codec = match (&hdr[112..116], u16_at(&hdr, 186), &hdr[188..192]) {
        (b"DIB ", 24, [0, 0, 0, 0]) => AviCodec::Rgb24,
        (b"ZMBV", 32, b"ZMBV") if u32_at(&hdr, 152) == 0 => AviCodec::Zmbv,
        // A VFW driver can use the same FourCC with its own packet format.
        (b"H264", 24, b"H264") if h264::AVAILABLE && u32_at(&hdr, 152) == 0 => AviCodec::H264,
        (handler, _, _)
            if handler != b"DIB "
                && handler != b"ZMBV"
                && handler != [0; 4]
                && u32_at(&hdr, 152) == 0 =>
        {
            AviCodec::Vfw(None)
        }
        _ => return Err("Unexpected AVI codec or pixel format".into()),
    };
    if !matches!(codec, AviCodec::Vfw(_)) && strf_chunk_size != 40 {
        return Err("Invalid built-in video format length".into());
    }
    file.seek(SeekFrom::Start(172 + padded_format))
        .map_err(|e| e.to_string())?;
    let (audio, audio_frames) = if streams == 2 {
        let mut a = [0u8; AUDIO_LIST_SIZE];
        file.read_exact(&mut a).map_err(|e| e.to_string())?;
        let format = AudioFormat {
            rate: u32_at(&a, 88),
            channels: u16_at(&a, 86),
        };
        if &a[..4] != b"LIST"
            || u32_at(&a, 4) != 92
            || &a[8..16] != b"strlstrh"
            || u32_at(&a, 16) != 56
            || &a[20..24] != b"auds"
            || &a[76..80] != b"strf"
            || u32_at(&a, 80) != 16
            || u16_at(&a, 84) != 1
            || !(1..=2).contains(&format.channels)
            || !(8_000..=192_000).contains(&format.rate)
            || u16_at(&a, 98) != 16
        {
            return Err("Invalid AVI PCM format".into());
        }
        let align = u32::from(format.channels) * 2;
        if u32_at(&a, 40) != align
            || u32_at(&a, 44) != format.rate * align
            || u32_at(&a, 64) != align
            || u32_at(&a, 92) != format.rate * align
            || u32::from(u16_at(&a, 96)) != align
        {
            return Err("Invalid AVI PCM alignment or rate".into());
        }
        (Some(format), u32_at(&a, 52))
    } else {
        (None, 0)
    };
    let mut movi = [0; 12];
    file.read_exact(&mut movi).map_err(|e| e.to_string())?;
    let movi_start = file.stream_position().map_err(|e| e.to_string())?;
    if &movi[..4] != b"LIST" || &movi[8..] != b"movi" || u64::from(hdrl_size) + 32 != movi_start {
        return Err("Invalid hdrl length or missing LIST movi".into());
    }
    let movi_list_size = u32_at(&movi, 4);
    let movi_end = movi_start - 4 + u64::from(movi_list_size);
    if movi_list_size < 4 || movi_end + 8 > file_size {
        return Err("movi LIST overflows file".into());
    }

    let expected_frame_bytes = (u64::from(width) * 3)
        .next_multiple_of(4)
        .checked_mul(u64::from(height))
        .ok_or("Invalid AVI dimensions")?;
    let mut chunk_pos = movi_start;
    let mut audio_bytes = 0u64;
    let mut ch_hdr = [0u8; 8];
    file.seek(SeekFrom::Start(movi_end))
        .and_then(|_| file.read_exact(&mut ch_hdr))
        .map_err(|e| format!("read idx1 header: {e}"))?;
    let idx1_size = u32_at(&ch_hdr, 4);
    if &ch_hdr[..4] != b"idx1"
        || u64::from(idx1_size) != 16 * u64::from(avih_total_frames) * u64::from(streams)
        || movi_end + 8 + u64::from(idx1_size) != file_size
    {
        return Err("Invalid idx1 header or length".into());
    }

    for i in 0..idx1_size / 16 {
        let mut entry = [0u8; 16];
        file.seek(SeekFrom::Start(movi_end + 8 + u64::from(i) * 16))
            .and_then(|_| file.read_exact(&mut entry))
            .map_err(|e| format!("read idx1 entry {i}: {e}"))?;
        file.seek(SeekFrom::Start(chunk_pos))
            .and_then(|_| file.read_exact(&mut ch_hdr))
            .map_err(|e| format!("read packet at {chunk_pos}: {e}"))?;
        let is_pcm = i % streams == 1;
        let id = if is_pcm { b"01wb" } else { b"00dc" };
        if &ch_hdr[..4] != id {
            return Err(format!("Unexpected AVI packet at {chunk_pos}"));
        }
        let sz = u32_at(&ch_hdr, 4);
        let key = if is_pcm {
            let align = 2 * u32::from(audio.unwrap().channels);
            if sz % align != 0 {
                return Err("Incomplete AVI PCM packet".into());
            }
            audio_bytes += u64::from(sz);
            true
        } else if matches!(codec, AviCodec::Vfw(_)) {
            let key = u32_at(&entry, 4) == 0x10;
            if i == 0 && (!key || sz == 0) {
                return Err("VFW volume must begin with a keyframe".into());
            }
            key
        } else if codec == AviCodec::H264 {
            let key = h264_keyframe(&mut file, sz)?;
            if i == 0 && !key {
                return Err("H.264 volume must begin with an IDR frame".into());
            }
            key
        } else if codec == AviCodec::Zmbv {
            let mut packet = [0; 7];
            file.read_exact(&mut packet[..1])
                .map_err(|e| e.to_string())?;
            match packet[0] {
                1 if sz > 7 => {
                    file.read_exact(&mut packet[1..])
                        .map_err(|e| e.to_string())?;
                    if packet != zmbv::KEY_HEADER {
                        return Err(format!("Invalid ZMBV keyframe header at frame {i}"));
                    }
                    true
                }
                0 if i > 0 && sz > 1 => false,
                _ => return Err(format!("Invalid ZMBV packet at frame {i}")),
            }
        } else {
            if u64::from(sz) != expected_frame_bytes {
                return Err(format!("Unexpected RGB24 packet size {sz}"));
            }
            true
        };
        if &entry[..4] != id
            || u32_at(&entry, 4) != if key { 0x10 } else { 0 }
            || movi_start - 4 + u64::from(u32_at(&entry, 8)) != chunk_pos
            || u32_at(&entry, 12) != sz
        {
            return Err(format!("idx1 entry {i} does not match frame"));
        }
        chunk_pos += 8 + u64::from(sz).next_multiple_of(2);
    }
    if chunk_pos != movi_end {
        return Err("movi end/count mismatch".into());
    }

    if let Some(a) = audio {
        if audio_bytes != u64::from(audio_frames) * u64::from(a.channels) * 2 {
            return Err("AVI PCM stream length mismatch".into());
        }
    }

    Ok(RiffAudit {
        audio,
        audio_frames,
        movi_start,
        codec,
        file_size,
        riff_declared_size,
        hdrl_size,
        strl_size,
        avih_total_frames,
        strh_length_at_140,
        strf_chunk_size,
        bi_size,
        width,
        height,
        movi_list_size,
        idx1_size,
        decoded_chunk_count: avih_total_frames,
    })
}
