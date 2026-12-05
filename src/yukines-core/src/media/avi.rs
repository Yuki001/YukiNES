//! Uncompressed AVI writer (24-bit BGR, bottom-up frames).
//!
//! Uncompressed RIFF AVI writer with fixed stream header offsets patched on close.

use std::io::{Seek, SeekFrom, Write};

use crate::error::EmuResult;

const OFS_RIFF_SIZE: u64 = 4;
const OFS_TOTAL_FRAMES: u64 = 48;
const OFS_AVIH_LENGTH: u64 = 84;
const OFS_STRH_LENGTH: u64 = 144;

/// Writes a RIFF AVI file with one `00dc` chunk per frame plus an `idx1` index.
#[derive(Debug)]
pub struct AviWriter {
    file: std::fs::File,
    width: usize,
    height: usize,
    fps: u32,
    frame_bytes: usize,
    frames: u32,
    idx_offsets: Vec<u32>,
    /// Stream position of the `movi` LIST size field.
    movi_size_pos: u64,
    /// Stream position right after the `movi` fourcc.
    movi_chunk_base: u64,
    finished: bool,
}

impl AviWriter {
    /// Creates the file and writes the RIFF/hdrl/strl headers.
    pub fn new(path: &std::path::Path, width: usize, height: usize, fps: u32) -> EmuResult<Self> {
        let file = std::fs::File::create(path)?;
        let mut writer = AviWriter {
            file,
            width,
            height,
            fps,
            frame_bytes: width * height * 3,
            frames: 0,
            idx_offsets: Vec::new(),
            movi_size_pos: 0,
            movi_chunk_base: 0,
            finished: false,
        };
        writer.write_header()?;
        Ok(writer)
    }

    fn write_header(&mut self) -> EmuResult<()> {
        let frame_bytes = self.frame_bytes as u32;
        let fps = self.fps;

        self.put(b"RIFF")?;
        self.put_u32(0)?;
        self.put(b"AVI ")?;

        // ---- hdrl ----
        let hdrl_list_size = 4 + (8 + 56) + (4 + (8 + 56) + (8 + 40));
        self.put(b"LIST")?;
        self.put_u32(hdrl_list_size as u32)?;
        self.put(b"hdrl")?;
        self.put(b"avih")?;
        self.put_u32(56)?;
        self.put_u32(1_000_000 / fps)?; // dwMicroSecPerFrame
        self.put_u32(frame_bytes * fps)?; // dwMaxBytesPerSec
        self.put_u32(0)?; // padding granularity
        self.put_u32(0x10)?; // AVIF_HASINDEX
        self.put_u32(0)?; // dwTotalFrames (patched)
        self.put_u32(0)?; // dwInitialFrames
        self.put_u32(1)?; // dwStreams
        self.put_u32(frame_bytes)?; // suggested buffer
        self.put_u32(self.width as u32)?;
        self.put_u32(self.height as u32)?;
        self.put_u32(1)?; // scale
        self.put_u32(fps)?; // rate
        self.put_u32(0)?; // start
        self.put_u32(0)?; // dwLength (patched)

        let strl_list_size = 4 + (8 + 56) + (8 + 40);
        self.put(b"LIST")?;
        self.put_u32(strl_list_size as u32)?;
        self.put(b"strl")?;
        self.put(b"strh")?;
        self.put_u32(56)?;
        self.put(b"vids")?;
        self.put(b"DIB ")?;
        self.put_u32(0)?; // flags
        self.put_u32(0)?; // priority + language
        self.put_u32(0)?; // initialFrames
        self.put_u32(1)?; // scale
        self.put_u32(fps)?; // rate
        self.put_u32(0)?; // start
        self.put_u32(0)?; // length (patched)
        self.put_u32(frame_bytes)?; // suggested buffer
        self.put_u32(0xFFFF_FFFF)?; // quality
        self.put_u32(frame_bytes)?; // sample size
        self.put_i16(0)?; // rcFrame left
        self.put_i16(0)?; // rcFrame top
        self.put_i16(self.width as i16)?; // rcFrame right
        self.put_i16(self.height as i16)?; // rcFrame bottom
        self.put(b"strf")?;
        self.put_u32(40)?;
        self.put_u32(40)?; // biSize
        self.put_u32(self.width as u32)?;
        self.put_u32(self.height as u32)?;
        self.put_i16(1)?; // planes
        self.put_i16(24)?; // bit count
        self.put_u32(0)?; // BI_RGB
        self.put_u32(frame_bytes)?; // size image
        // The reference writer emits five zero dwords here (declared chunk size
        // is 40, so the payload is 44 bytes).
        // recordings must match byte for byte.
        self.put_u32(0)?;
        self.put_u32(0)?;
        self.put_u32(0)?;
        self.put_u32(0)?;
        self.put_u32(0)?;

        // ---- movi ----
        self.put(b"LIST")?;
        self.movi_size_pos = self.file.stream_position()?;
        self.put_u32(0)?; // movi list size (patched on finish)
        self.put(b"movi")?;
        self.movi_chunk_base = self.file.stream_position()?;
        Ok(())
    }

    /// Appends one frame from an ARGB framebuffer.
    pub fn write_frame(&mut self, argb: &[u32], width: usize, height: usize) -> EmuResult<()> {
        self.idx_offsets
            .push((self.file.stream_position()? - self.movi_chunk_base) as u32);
        self.put(b"00dc")?;
        self.put_u32(self.frame_bytes as u32)?;

        let mut row = vec![0u8; self.width * 3];
        for y in (0..height).rev() {
            let src_row = y * width;
            for x in 0..width.min(self.width) {
                let c = argb[src_row + x];
                row[x * 3] = c as u8;
                row[x * 3 + 1] = (c >> 8) as u8;
                row[x * 3 + 2] = (c >> 16) as u8;
            }
            self.put(&row)?;
        }
        self.frames += 1;
        Ok(())
    }

    /// Writes the index and patches the RIFF/size fields. Called by `Drop` too.
    pub fn finish(&mut self) -> EmuResult<()> {
        if self.finished {
            return Ok(());
        }
        self.finished = true;

        // idx1 index
        let end_of_movi_data = self.file.stream_position()?;
        self.put(b"idx1")?;
        self.put_u32(16 * self.frames)?;
        for off in self.idx_offsets.clone() {
            self.put(b"00dc")?;
            self.put_u32(0x10)?; // AVIIF_KEYFRAME
            self.put_u32(off)?;
            self.put_u32(self.frame_bytes as u32)?;
        }

        // patch sizes
        let file_size = self.file.stream_position()?;
        self.file.seek(SeekFrom::Start(OFS_RIFF_SIZE))?;
        self.put_u32((file_size - 8) as u32)?;
        self.file.seek(SeekFrom::Start(OFS_TOTAL_FRAMES))?;
        self.put_u32(self.frames)?;
        self.file.seek(SeekFrom::Start(OFS_AVIH_LENGTH))?;
        self.put_u32(self.frames)?;
        self.file.seek(SeekFrom::Start(OFS_STRH_LENGTH))?;
        self.put_u32(self.frames)?;
        self.file.seek(SeekFrom::Start(self.movi_size_pos))?;
        self.put_u32((end_of_movi_data - (self.movi_size_pos + 4)) as u32)?;
        self.file.flush()?;
        Ok(())
    }

    fn put(&mut self, bytes: &[u8]) -> EmuResult<()> {
        self.file.write_all(bytes)?;
        Ok(())
    }

    fn put_u32(&mut self, value: u32) -> EmuResult<()> {
        self.put(&value.to_le_bytes())
    }

    fn put_i16(&mut self, value: i16) -> EmuResult<()> {
        self.put(&value.to_le_bytes())
    }
}

impl Drop for AviWriter {
    fn drop(&mut self) {
        let _ = self.finish();
    }
}
