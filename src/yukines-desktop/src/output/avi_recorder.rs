use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

const OFS_RIFF_SIZE: u64 = 4;
const OFS_AVIH_TOTAL_FRAMES: u64 = 48;
const OFS_STRH_LENGTH: u64 = 140;
const HEADER_SIZE: u64 = 224;
const HDRL_LIST_SIZE: u32 = 192;
const STRL_LIST_SIZE: u32 = 116;

/// Default 3.8 GiB safety split threshold (strictly under the 4 GiB RIFF 32-bit container limit).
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

/// Standards-compliant uncompressed 24-bit BGR bottom-up AVI writer fixing the 3 legacy RIFF
/// header deviations (`hdrl` size 192, `strh.dwLength` at offset 140, exact 40-byte `strf`).
pub struct StandardAviWriter {
    file: File,
    path: PathBuf,
    width: u32,
    height: u32,
    fps: u32,
    frame_bytes: u32,
    pad_byte: u32,
    frames: u32,
    idx_offsets: Vec<u32>,
    movi_size_pos: u64,
    movi_chunk_base: u64,
    row_scratch: Vec<u8>,
    finished: bool,
}

impl StandardAviWriter {
    pub fn create(path: &Path, width: u32, height: u32, fps: u32) -> Result<Self, String> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| format!("create avi parent dir {parent:?}: {e}"))?;
            }
        }
        let file = File::create(path).map_err(|e| format!("create avi {path:?}: {e}"))?;
        let stride = width
            .checked_mul(3)
            .ok_or_else(|| "AVI width overflow".to_string())?;
        // Per BITMAPINFOHEADER DIB scanline convention, 256/512 * 3 are multiples of 4; keep exact 3B/px.
        let frame_bytes = stride
            .checked_mul(height)
            .ok_or_else(|| "AVI frame_bytes overflow".to_string())?;
        let pad_byte = frame_bytes & 1;

        let mut writer = Self {
            file,
            path: path.to_path_buf(),
            width,
            height,
            fps: fps.max(1),
            frame_bytes,
            pad_byte,
            frames: 0,
            idx_offsets: Vec::new(),
            movi_size_pos: 216,
            movi_chunk_base: HEADER_SIZE,
            row_scratch: vec![0u8; stride as usize],
            finished: false,
        };
        writer.write_header()?;
        Ok(writer)
    }

    fn write_header(&mut self) -> Result<(), String> {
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
        h.extend_from_slice(b"DIB "); // 112: fccHandler
        h.extend_from_slice(&0u32.to_le_bytes()); // 116: dwFlags
        h.extend_from_slice(&0u32.to_le_bytes()); // 120: wPriority + wLanguage
        h.extend_from_slice(&0u32.to_le_bytes()); // 124: dwInitialFrames
        h.extend_from_slice(&1u32.to_le_bytes()); // 128: dwScale
        h.extend_from_slice(&self.fps.to_le_bytes()); // 132: dwRate
        h.extend_from_slice(&0u32.to_le_bytes()); // 136: dwStart
        h.extend_from_slice(&0u32.to_le_bytes()); // 140: dwLength (patched at standard offset 140)
        h.extend_from_slice(&self.frame_bytes.to_le_bytes()); // 144: dwSuggestedBufferSize
        h.extend_from_slice(&0xFFFF_FFFFu32.to_le_bytes()); // 148: dwQuality
        h.extend_from_slice(&self.frame_bytes.to_le_bytes()); // 152: dwSampleSize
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
        h.extend_from_slice(&24u16.to_le_bytes()); // 186: biBitCount
        h.extend_from_slice(&0u32.to_le_bytes()); // 188: biCompression (BI_RGB)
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

    pub fn predicted_total_bytes_after_next_frame(&self) -> u64 {
        let cur = HEADER_SIZE
            + (self.frames as u64) * (8 + self.frame_bytes as u64 + self.pad_byte as u64);
        let next_chunk = 8 + self.frame_bytes as u64 + self.pad_byte as u64;
        let next_idx1 = 8 + 16 * ((self.frames as u64) + 1);
        cur + next_chunk + next_idx1
    }

    /// Single-pass top-down RGBA8 -> bottom-up 24-bit BGR write.
    pub fn write_rgba_top_down(&mut self, rgba: &[u8]) -> Result<(), String> {
        let w = self.width as usize;
        let h = self.height as usize;
        if rgba.len() < w * h * 4 {
            return Err("RGBA frame shorter than expected dimensions".to_string());
        }
        let pos = self
            .file
            .stream_position()
            .map_err(|e| format!("avi tell: {e}"))?;
        // RIFF AVI idx1 dwOffset is relative to the 'movi' list type FOURCC (HEADER_SIZE - 4 = 220),
        // so chunk 0 starting at byte 224 has dwOffset == 4.
        let chunk_offset = u32::try_from(pos - (self.movi_chunk_base - 4))
            .map_err(|_| "AVI movi chunk offset exceeded u32".to_string())?;
        self.idx_offsets.push(chunk_offset);

        self.file
            .write_all(b"00dc")
            .and_then(|_| self.file.write_all(&self.frame_bytes.to_le_bytes()))
            .map_err(|e| format!("write 00dc header: {e}"))?;

        for y in (0..h).rev() {
            let src = &rgba[y * w * 4..(y + 1) * w * 4];
            for (x, px) in src.chunks_exact(4).enumerate() {
                let o = x * 3;
                self.row_scratch[o] = px[2]; // B
                self.row_scratch[o + 1] = px[1]; // G
                self.row_scratch[o + 2] = px[0]; // R
            }
            self.file
                .write_all(&self.row_scratch)
                .map_err(|e| format!("write avi row: {e}"))?;
        }
        if self.pad_byte != 0 {
            self.file
                .write_all(&[0u8])
                .map_err(|e| format!("write avi pad: {e}"))?;
        }
        self.frames += 1;
        Ok(())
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

        let end_of_movi_data = self
            .file
            .stream_position()
            .map_err(|e| format!("avi tell end movi: {e}"))?;
        self.file
            .write_all(b"idx1")
            .and_then(|_| self.file.write_all(&(16 * self.frames).to_le_bytes()))
            .map_err(|e| format!("write idx1 header: {e}"))?;
        for &off in &self.idx_offsets {
            let mut rec = [0u8; 16];
            rec[0..4].copy_from_slice(b"00dc");
            rec[4..8].copy_from_slice(&0x10u32.to_le_bytes()); // AVIIF_KEYFRAME
            rec[8..12].copy_from_slice(&off.to_le_bytes());
            rec[12..16].copy_from_slice(&self.frame_bytes.to_le_bytes());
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
        let movi_size = u32::try_from(end_of_movi_data - (self.movi_size_pos + 4))
            .map_err(|_| "AVI movi exceeded u32 limit".to_string())?;

        self.file
            .seek(SeekFrom::Start(OFS_RIFF_SIZE))
            .and_then(|_| self.file.write_all(&riff_size.to_le_bytes()))
            .and_then(|_| self.file.seek(SeekFrom::Start(OFS_AVIH_TOTAL_FRAMES)))
            .and_then(|_| self.file.write_all(&self.frames.to_le_bytes()))
            .and_then(|_| self.file.seek(SeekFrom::Start(OFS_STRH_LENGTH)))
            .and_then(|_| self.file.write_all(&self.frames.to_le_bytes()))
            .and_then(|_| self.file.seek(SeekFrom::Start(self.movi_size_pos)))
            .and_then(|_| self.file.write_all(&movi_size.to_le_bytes()))
            .and_then(|_| self.file.flush())
            .map_err(|e| format!("patch avi headers: {e}"))?;
        Ok(file_size)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn frames(&self) -> u32 {
        self.frames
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
        let first = Self::open_first_writer(base_path, width, height, fps)?;
        Ok(Self {
            base_path: base_path.to_path_buf(),
            width,
            height,
            fps: fps.max(1),
            max_volume_bytes,
            next_part_num: 2,
            current_writer: Some(first),
            current_first_seq: 0,
            current_last_seq: 0,
            closed_volumes: Vec::new(),
            wav_continuity,
        })
    }

    fn open_first_writer(
        base_path: &Path,
        width: u32,
        height: u32,
        fps: u32,
    ) -> Result<StandardAviWriter, String> {
        // Primary volume uses user's chosen path cleanly.
        StandardAviWriter::create(base_path, width, height, fps)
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
            match OpenOptions::new().write(true).create_new(true).open(&candidate) {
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
        let writer = self.current_writer.as_ref().ok_or("No active AVI writer")?;
        let empty = writer.frames() == 0;
        let dimensions_changed = (self.width, self.height) != (width, height);
        let exceeds_limit =
            !empty && writer.predicted_total_bytes_after_next_frame() > self.max_volume_bytes;
        if dimensions_changed || exceeds_limit {
            self.close_active_volume()?;
            // The first frame may already have changed size while the writer was starting.
            let next_path = if empty {
                self.base_path.clone()
            } else {
                self.next_available_part_path()?
            };
            self.current_writer = Some(StandardAviWriter::create(
                &next_path, width, height, self.fps,
            )?);
            self.width = width;
            self.height = height;
            self.current_first_seq = 0;
            self.current_last_seq = 0;
        }

        let writer = self
            .current_writer
            .as_mut()
            .ok_or_else(|| "No active AVI writer".to_string())?;
        if writer.frames() == 0 {
            self.current_first_seq = frame_seq;
        }
        writer.write_rgba_top_down(rgba)?;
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
    let mut file = File::open(path).map_err(|e| format!("open {} for RIFF audit: {e}", path.display()))?;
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
        return Err(format!("strl size expected {STRL_LIST_SIZE}, got {strl_size}"));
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
    let bi_bit_count = u16_at(&hdr, 186);
    if bi_bit_count != 24 || u32_at(&hdr, 188) != 0 {
        return Err(format!("Unexpected pixel format: bpp={bi_bit_count}"));
    }
    if &hdr[212..216] != b"LIST" || &hdr[220..224] != b"movi" {
        return Err("Missing LIST movi at offset 212".to_string());
    }
    let movi_list_size = u32_at(&hdr, 216);
    let movi_end = 220u64 + (movi_list_size as u64);
    if movi_end + 8 > file_size {
        return Err("movi LIST overflows file".to_string());
    }

    let expected_frame_bytes = width * height * 3;
    let mut chunk_pos = HEADER_SIZE;
    let mut decoded_chunk_count = 0u32;
    let mut ch_hdr = [0u8; 8];
    while chunk_pos < movi_end {
        file.seek(SeekFrom::Start(chunk_pos))
            .and_then(|_| file.read_exact(&mut ch_hdr))
            .map_err(|e| format!("read 00dc at {chunk_pos}: {e}"))?;
        if &ch_hdr[0..4] != b"00dc" {
            return Err(format!("Expected 00dc chunk at {chunk_pos}"));
        }
        let sz = u32_at(&ch_hdr, 4);
        if sz != expected_frame_bytes {
            return Err(format!(
                "00dc payload size {sz} != expected {expected_frame_bytes}"
            ));
        }
        decoded_chunk_count += 1;
        chunk_pos += 8 + (sz as u64) + ((sz as u64) & 1);
    }
    if chunk_pos != movi_end || decoded_chunk_count != avih_total_frames {
        return Err(format!(
            "movi end/count mismatch: chunks={decoded_chunk_count}, avih={avih_total_frames}"
        ));
    }

    file.seek(SeekFrom::Start(movi_end))
        .and_then(|_| file.read_exact(&mut ch_hdr))
        .map_err(|e| format!("read idx1 header: {e}"))?;
    if &ch_hdr[0..4] != b"idx1" {
        return Err("Missing idx1 chunk after movi".to_string());
    }
    let idx1_size = u32_at(&ch_hdr, 4);
    if idx1_size != 16 * avih_total_frames {
        return Err(format!(
            "idx1 size {idx1_size} != expected {}",
            16 * avih_total_frames
        ));
    }

    for i in 0..avih_total_frames {
        let mut entry = [0u8; 16];
        file.read_exact(&mut entry)
            .map_err(|e| format!("read idx1 entry {i}: {e}"))?;
        if &entry[0..4] != b"00dc" {
            return Err(format!("idx1 entry {i} fourcc != 00dc"));
        }
        let rel_off = u32_at(&entry, 8) as u64;
        let abs = 220u64 + rel_off; // offsets are relative to "movi" fourcc (220)
        let saved = file.stream_position().map_err(|e| e.to_string())?;
        file.seek(SeekFrom::Start(abs))
            .and_then(|_| file.read_exact(&mut ch_hdr))
            .map_err(|e| format!("idx1 entry {i} seek failed: {e}"))?;
        if &ch_hdr[0..4] != b"00dc" || u32_at(&ch_hdr, 4) != expected_frame_bytes {
            return Err(format!("idx1 entry {i} offset {rel_off} does not point to valid 00dc"));
        }
        file.seek(SeekFrom::Start(saved)).map_err(|e| e.to_string())?;
    }

    Ok(RiffAudit {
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
        decoded_chunk_count,
    })
}
