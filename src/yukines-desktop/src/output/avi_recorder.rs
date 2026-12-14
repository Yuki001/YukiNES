use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

#[path = "zmbv.rs"]
mod zmbv;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum AviCodec {
    #[default]
    Zmbv,
    Rgb24,
}

impl AviCodec {
    pub fn from_config(config: &crate::config::Config) -> Self {
        if config.text("RecordCodec", "").eq_ignore_ascii_case("RGB24") {
            Self::Rgb24
        } else {
            Self::default()
        }
    }
}

const OFS_RIFF_SIZE: u64 = 4;
const OFS_AVIH_TOTAL_FRAMES: u64 = 48;
const OFS_STRH_LENGTH: u64 = 140;
const HEADER_SIZE: u64 = 224;
const HDRL_LIST_SIZE: u32 = 192;
const STRL_LIST_SIZE: u32 = 116;

/// Default 3.8 GB safety split threshold below the 4 GiB RIFF limit.
pub const DEFAULT_MAX_VOLUME_BYTES: u64 = 3_800_000_000;

/// Companion metadata noting independent continuous WAV alignment across AVI volume splits.
#[derive(Debug, Clone)]
pub struct CompanionWavContinuity {
    pub wav_path: Option<PathBuf>,
    pub start_frame_seq: u64,
    pub sample_rate: u32,
    pub fps: u32,
}

impl CompanionWavContinuity {
    pub fn description(&self) -> String {
        format!(
            "wav={:?}, start_seq={}, rate={}Hz, fps={}",
            self.wav_path, self.start_frame_seq, self.sample_rate, self.fps
        )
    }
}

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
    pub movi_list_size: u32,
    pub idx1_size: u32,
    pub decoded_chunk_count: u32,
}

struct IndexEntry {
    offset: u32,
    size: u32,
    key: bool,
}

/// One RIFF volume. Compression state and the seek index restart together.
pub struct StandardAviWriter {
    file: File,
    path: PathBuf,
    width: u32,
    height: u32,
    fps: u32,
    frame_bytes: u32,
    zmbv: Option<zmbv::Encoder>,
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
        if width == 0 || height == 0 {
            return Err("Empty AVI dimensions".into());
        }
        let rgba_bytes = width
            .checked_mul(height)
            .and_then(|n| n.checked_mul(4))
            .ok_or("AVI frame size overflow")?;
        let frame_bytes = match codec {
            AviCodec::Rgb24 => (width * 3).next_multiple_of(4) * height,
            AviCodec::Zmbv => rgba_bytes,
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
            fps: fps.max(1),
            frame_bytes,
            zmbv: (codec == AviCodec::Zmbv).then(zmbv::Encoder::new),
            index: Vec::new(),
            movi_bytes: 0,
            bgr: Vec::new(),
            finished: false,
        };
        writer.write_header()?;
        Ok(writer)
    }

    fn write_header(&mut self) -> Result<(), String> {
        let compressed = self.zmbv.is_some();
        let sample_size = if compressed { 0 } else { self.frame_bytes };
        let mut h = Vec::with_capacity(HEADER_SIZE as usize);
        h.extend_from_slice(b"RIFF");
        h.extend_from_slice(&0u32.to_le_bytes()); // offset 4: patched on finish
        h.extend_from_slice(b"AVI ");

        // offset 12: LIST 'hdrl' (size 192 = 4 + (8+56) + (8+116))
        h.extend_from_slice(b"LIST");
        h.extend_from_slice(&HDRL_LIST_SIZE.to_le_bytes());
        h.extend_from_slice(b"hdrl");

        // offset 24: avih (56 bytes payload, offset 32..88)
        h.extend_from_slice(b"avih");
        h.extend_from_slice(&56u32.to_le_bytes());
        h.extend_from_slice(&(1_000_000u32 / self.fps).to_le_bytes()); // 32: dwMicroSecPerFrame
        h.extend_from_slice(&(self.frame_bytes.saturating_mul(self.fps)).to_le_bytes()); // 36: dwMaxBytesPerSec
        h.extend_from_slice(&0u32.to_le_bytes()); // 40: dwPaddingGranularity
        h.extend_from_slice(&0x10u32.to_le_bytes()); // 44: dwFlags (AVIF_HASINDEX)
        h.extend_from_slice(&0u32.to_le_bytes()); // 48: dwTotalFrames (patched)
        h.extend_from_slice(&0u32.to_le_bytes()); // 52: dwInitialFrames
        h.extend_from_slice(&1u32.to_le_bytes()); // 56: dwStreams
        h.extend_from_slice(&self.frame_bytes.to_le_bytes()); // 60: dwSuggestedBufferSize
        h.extend_from_slice(&self.width.to_le_bytes()); // 64: dwWidth
        h.extend_from_slice(&self.height.to_le_bytes()); // 68: dwHeight
        h.extend_from_slice(&[0u8; 16]); // 72..88: dwReserved[4]

        // offset 88: LIST 'strl' (size 116 = 4 + (8+56) + (8+40))
        h.extend_from_slice(b"LIST");
        h.extend_from_slice(&STRL_LIST_SIZE.to_le_bytes());
        h.extend_from_slice(b"strl");

        // offset 100: strh (56 bytes payload, offset 108..164)
        h.extend_from_slice(b"strh");
        h.extend_from_slice(&56u32.to_le_bytes());
        h.extend_from_slice(b"vids"); // 108: fccType
        h.extend_from_slice(if compressed { b"ZMBV" } else { b"DIB " }); // 112: fccHandler
        h.extend_from_slice(&0u32.to_le_bytes()); // 116: dwFlags
        h.extend_from_slice(&0u32.to_le_bytes()); // 120: wPriority + wLanguage
        h.extend_from_slice(&0u32.to_le_bytes()); // 124: dwInitialFrames
        h.extend_from_slice(&1u32.to_le_bytes()); // 128: dwScale
        h.extend_from_slice(&self.fps.to_le_bytes()); // 132: dwRate
        h.extend_from_slice(&0u32.to_le_bytes()); // 136: dwStart
        h.extend_from_slice(&0u32.to_le_bytes()); // 140: dwLength (patched at standard offset 140)
        h.extend_from_slice(&self.frame_bytes.to_le_bytes()); // 144: dwSuggestedBufferSize
        h.extend_from_slice(&0xFFFF_FFFFu32.to_le_bytes()); // 148: dwQuality
        h.extend_from_slice(&sample_size.to_le_bytes()); // 152: dwSampleSize
        h.extend_from_slice(&0i16.to_le_bytes()); // 156: rcFrame.left
        h.extend_from_slice(&0i16.to_le_bytes()); // 158: rcFrame.top
        h.extend_from_slice(&(self.width as i16).to_le_bytes()); // 160: rcFrame.right
        h.extend_from_slice(&(self.height as i16).to_le_bytes()); // 162: rcFrame.bottom

        // offset 164: strf (exact 40-byte BITMAPINFOHEADER, offset 172..212)
        h.extend_from_slice(b"strf");
        h.extend_from_slice(&40u32.to_le_bytes());
        h.extend_from_slice(&40u32.to_le_bytes()); // 172: biSize
        h.extend_from_slice(&(self.width as i32).to_le_bytes()); // 176: biWidth
        h.extend_from_slice(&(self.height as i32).to_le_bytes()); // 180: biHeight
        h.extend_from_slice(&1u16.to_le_bytes()); // 184: biPlanes
        if compressed {
            h.extend_from_slice(&32u16.to_le_bytes());
            h.extend_from_slice(b"ZMBV");
        } else {
            h.extend_from_slice(&24u16.to_le_bytes());
            h.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
        }
        h.extend_from_slice(&self.frame_bytes.to_le_bytes()); // 192: biSizeImage
        h.extend_from_slice(&[0u8; 16]); // 196..212: XPels, YPels, ClrUsed, ClrImportant

        // offset 212: LIST 'movi'
        h.extend_from_slice(b"LIST");
        h.extend_from_slice(&0u32.to_le_bytes()); // 216: movi_size_pos
        h.extend_from_slice(b"movi"); // 220..224

        debug_assert_eq!(h.len() as u64, HEADER_SIZE);
        self.file
            .write_all(&h)
            .map_err(|e| format!("write avi header: {e}"))?;
        Ok(())
    }

    /// Exact for RGB24. For ZMBV the next packet is estimated at its uncompressed
    /// size. Volume rotation always uses the actual encoded length.
    pub fn predicted_total_bytes_after_next_frame(&self) -> u64 {
        self.size_before_next_payload() + u64::from(self.frame_bytes)
    }

    fn size_before_next_payload(&self) -> u64 {
        let index = 8 + 16 * (u64::from(self.frames()) + 1);
        HEADER_SIZE + self.movi_bytes + 8 + index
    }

    pub fn write_rgba_top_down(&mut self, rgba: &[u8]) -> Result<(), String> {
        self.write_if_fits(rgba, u32::MAX as u64)?
            .then_some(())
            .ok_or_else(|| "AVI volume exceeded RIFF size limit".into())
    }

    /// A rejected packet advances the compressor. Close this volume and re-encode
    /// that frame as a keyframe in a fresh writer.
    fn write_if_fits(&mut self, rgba: &[u8], limit: u64) -> Result<bool, String> {
        if self.finished {
            return Err("Cannot append to a finalized AVI volume".into());
        }
        let w = self.width as usize;
        let h = self.height as usize;
        let rgba = rgba
            .get(..w * h * 4)
            .ok_or("RGBA frame shorter than expected dimensions")?;
        let frames = self.frames();
        let base_bytes = self.size_before_next_payload();
        let key = self.zmbv.is_none() || frames % self.fps.saturating_mul(2) == 0;
        let payload = if let Some(encoder) = &mut self.zmbv {
            encoder
                .encode(rgba, w, key)
                .map_err(|e| format!("encode ZMBV: {e}"))?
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
            &self.bgr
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
        self.file
            .write_all(b"00dc")
            .and_then(|_| self.file.write_all(&size.to_le_bytes()))
            .and_then(|_| self.file.write_all(payload))
            .map_err(|e| format!("write AVI packet: {e}"))?;
        if size & 1 != 0 {
            self.file
                .write_all(&[0])
                .map_err(|e| format!("write AVI pad: {e}"))?;
        }
        self.index.push(IndexEntry {
            offset: (4 + self.movi_bytes) as u32, // Relative to the 'movi' FOURCC
            size,
            key,
        });
        self.movi_bytes += 8 + padded_bytes;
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
        self.file
            .write_all(b"idx1")
            .and_then(|_| self.file.write_all(&(16 * frames).to_le_bytes()))
            .map_err(|e| format!("write idx1 header: {e}"))?;
        for entry in &self.index {
            let mut rec = [0u8; 16];
            rec[0..4].copy_from_slice(b"00dc");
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

        self.file
            .seek(SeekFrom::Start(OFS_RIFF_SIZE))
            .and_then(|_| self.file.write_all(&riff_size.to_le_bytes()))
            .and_then(|_| self.file.seek(SeekFrom::Start(OFS_AVIH_TOTAL_FRAMES)))
            .and_then(|_| self.file.write_all(&frames.to_le_bytes()))
            .and_then(|_| self.file.seek(SeekFrom::Start(OFS_STRH_LENGTH)))
            .and_then(|_| self.file.write_all(&frames.to_le_bytes()))
            .and_then(|_| self.file.seek(SeekFrom::Start(216)))
            .and_then(|_| self.file.write_all(&movi_size.to_le_bytes()))
            .and_then(|_| self.file.flush())
            .map_err(|e| format!("patch avi headers: {e}"))?;
        Ok(file_size)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn frames(&self) -> u32 {
        self.index.len() as u32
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
    fps: u32,
    max_volume_bytes: u64,
    next_part_num: u32,
    current_writer: Option<StandardAviWriter>,
    current_first_seq: u64,
    current_last_seq: u64,
    closed_volumes: Vec<AviVolumeMeta>,
    pub wav_continuity: CompanionWavContinuity,
}

impl SplitAviRecorder {
    pub fn new(
        base_path: &Path,
        width: u32,
        height: u32,
        fps: u32,
        max_volume_bytes: u64,
        wav_continuity: CompanionWavContinuity,
    ) -> Result<Self, String> {
        Self::with_codec(
            base_path,
            width,
            height,
            fps,
            max_volume_bytes,
            wav_continuity,
            AviCodec::default(),
        )
    }

    pub fn with_codec(
        base_path: &Path,
        width: u32,
        height: u32,
        fps: u32,
        max_volume_bytes: u64,
        wav_continuity: CompanionWavContinuity,
        codec: AviCodec,
    ) -> Result<Self, String> {
        let first = StandardAviWriter::with_codec(base_path, width, height, fps, codec)?;
        Ok(Self {
            base_path: base_path.to_path_buf(),
            codec,
            width,
            height,
            fps: fps.max(1),
            max_volume_bytes: max_volume_bytes.min(u32::MAX as u64),
            next_part_num: 2,
            current_writer: Some(first),
            current_first_seq: 0,
            current_last_seq: 0,
            closed_volumes: Vec::new(),
            wav_continuity,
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
            fps: self.fps,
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
        let writer = self.current_writer.as_mut().ok_or("No active AVI writer")?;
        let empty = writer.frames() == 0;
        let dimensions_changed = (self.width, self.height) != (width, height);
        if dimensions_changed || !writer.write_if_fits(rgba, self.max_volume_bytes)? {
            self.close_active_volume()?;
            // The first frame may already have changed size while the writer was starting.
            let next_path = if empty {
                self.base_path.clone()
            } else {
                self.next_available_part_path()?
            };
            let mut next =
                StandardAviWriter::with_codec(&next_path, width, height, self.fps, self.codec)?;
            next.write_rgba_top_down(rgba)?;
            self.current_writer = Some(next);
            self.width = width;
            self.height = height;
            self.current_first_seq = frame_seq;
        } else if empty {
            self.current_first_seq = frame_seq;
        }
        self.current_last_seq = frame_seq;
        Ok(())
    }

    pub fn finish(mut self) -> Result<Vec<AviVolumeMeta>, String> {
        let _wav_desc = self.wav_continuity.description();
        self.close_active_volume()?;
        Ok(self.closed_volumes)
    }
}

/// Strictly validates RIFF/AVI structure, exact header offsets (`hdrl` size, `strh.dwLength` @ 140,
/// `strf` 40 bytes), `movi` frame chunks, and every `idx1` offset.
pub fn strict_verify_avi_riff(path: &Path) -> Result<RiffAudit, String> {
    let mut file =
        File::open(path).map_err(|e| format!("open {} for RIFF audit: {e}", path.display()))?;
    let file_size = file
        .metadata()
        .map_err(|e| format!("stat {}: {e}", path.display()))?
        .len();
    if file_size < HEADER_SIZE {
        return Err(format!("AVI too small ({file_size} bytes)"));
    }

    let mut hdr = [0u8; HEADER_SIZE as usize];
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
    if hdrl_size != HDRL_LIST_SIZE {
        return Err(format!(
            "hdrl LIST size mismatch: expected {HDRL_LIST_SIZE}, got {hdrl_size}"
        ));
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
    if strl_size != STRL_LIST_SIZE {
        return Err(format!(
            "strl size expected {STRL_LIST_SIZE}, got {strl_size}"
        ));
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
    if strf_chunk_size != 40 || bi_size != 40 {
        return Err(format!(
            "strf size mismatch: chunk={strf_chunk_size}, biSize={bi_size}"
        ));
    }
    let codec = match (&hdr[112..116], u16_at(&hdr, 186), &hdr[188..192]) {
        (b"DIB ", 24, [0, 0, 0, 0]) => AviCodec::Rgb24,
        (b"ZMBV", 32, b"ZMBV") if u32_at(&hdr, 152) == 0 => AviCodec::Zmbv,
        _ => return Err("Unexpected AVI codec or pixel format".into()),
    };
    if &hdr[212..216] != b"LIST" || &hdr[220..224] != b"movi" {
        return Err("Missing LIST movi at offset 212".to_string());
    }
    let movi_list_size = u32_at(&hdr, 216);
    let movi_end = 220u64 + (movi_list_size as u64);
    if movi_end + 8 > file_size {
        return Err("movi LIST overflows file".to_string());
    }

    let expected_frame_bytes = (u64::from(width) * 3)
        .next_multiple_of(4)
        .checked_mul(u64::from(height))
        .ok_or("Invalid AVI dimensions")?;
    let mut chunk_pos = HEADER_SIZE;
    let mut ch_hdr = [0u8; 8];
    file.seek(SeekFrom::Start(movi_end))
        .and_then(|_| file.read_exact(&mut ch_hdr))
        .map_err(|e| format!("read idx1 header: {e}"))?;
    let idx1_size = u32_at(&ch_hdr, 4);
    if &ch_hdr[..4] != b"idx1"
        || u64::from(idx1_size) != 16 * u64::from(avih_total_frames)
        || movi_end + 8 + u64::from(idx1_size) != file_size
    {
        return Err("Invalid idx1 header or length".into());
    }

    for i in 0..avih_total_frames {
        let mut entry = [0u8; 16];
        file.seek(SeekFrom::Start(movi_end + 8 + u64::from(i) * 16))
            .and_then(|_| file.read_exact(&mut entry))
            .map_err(|e| format!("read idx1 entry {i}: {e}"))?;
        file.seek(SeekFrom::Start(chunk_pos))
            .and_then(|_| file.read_exact(&mut ch_hdr))
            .map_err(|e| format!("read 00dc at {chunk_pos}: {e}"))?;
        if &ch_hdr[0..4] != b"00dc" {
            return Err(format!("Expected 00dc chunk at {chunk_pos}"));
        }
        let sz = u32_at(&ch_hdr, 4);
        let key = if codec == AviCodec::Zmbv {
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
        if &entry[..4] != b"00dc"
            || u32_at(&entry, 4) != if key { 0x10 } else { 0 }
            || 220 + u64::from(u32_at(&entry, 8)) != chunk_pos
            || u32_at(&entry, 12) != sz
        {
            return Err(format!("idx1 entry {i} does not match frame"));
        }
        chunk_pos += 8 + u64::from(sz).next_multiple_of(2);
    }
    if chunk_pos != movi_end {
        return Err("movi end/count mismatch".into());
    }

    Ok(RiffAudit {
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
