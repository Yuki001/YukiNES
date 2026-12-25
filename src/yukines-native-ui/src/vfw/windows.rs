use super::{Config, WindowId};
use std::mem::{size_of, zeroed};
use std::ptr::null;
use windows_sys::Win32::Graphics::Gdi::{BITMAPINFOHEADER, BI_RGB};
use windows_sys::Win32::Media::Multimedia::{
    ICClose, ICCompress, ICCompressorChoose, ICCompressorFree, ICGetInfo, ICOpen, ICSendMessage,
    COMPVARS, HIC, ICCOMPRESSFRAMES, ICCOMPRESS_KEYFRAME, ICERR_OK, ICINFO, ICMF_CHOOSE_KEYFRAME,
    ICMODE_COMPRESS, ICM_COMPRESS_BEGIN, ICM_COMPRESS_END, ICM_COMPRESS_FRAMES_INFO,
    ICM_COMPRESS_GET_FORMAT, ICM_COMPRESS_GET_SIZE, ICM_COMPRESS_QUERY, ICM_GETDEFAULTQUALITY,
    ICM_GETSTATE, ICM_SETSTATE, VIDCF_FASTTEMPORALC, VIDCF_QUALITY, VIDCF_TEMPORAL,
};

const ICTYPE_VIDEO: u32 = u32::from_le_bytes(*b"vidc");
const AVIIF_KEYFRAME: u32 = 0x10;
const MAX_METADATA: usize = 16 * 1024 * 1024;

fn input_format(width: u32, height: u32) -> Result<BITMAPINFOHEADER, String> {
    let size = width
        .checked_mul(3)
        .and_then(|n| n.checked_next_multiple_of(4))
        .and_then(|n| n.checked_mul(height))
        .filter(|&n| n > 0)
        .ok_or("Invalid VFW frame dimensions")?;
    Ok(BITMAPINFOHEADER {
        biSize: size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: width as i32,
        biHeight: height as i32,
        biPlanes: 1,
        biBitCount: 24,
        biCompression: BI_RGB,
        biSizeImage: size,
        // No palette, masks or physical resolution.
        ..unsafe { zeroed() }
    })
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Settings {
    quality: Option<u32>,
    key_interval: i32,
    state: Vec<u8>,
}

pub(super) fn choose(owner: WindowId, width: u32, height: u32) -> Result<Option<Config>, String> {
    let input = input_format(width, height)?;
    let mut vars = COMPVARS {
        cbSize: size_of::<COMPVARS>() as i32,
        ..unsafe { zeroed() }
    };
    // Only the input format is needed to filter compatible compressors.
    let ok = unsafe {
        ICCompressorChoose(
            owner.raw() as _,
            ICMF_CHOOSE_KEYFRAME,
            (&raw const input).cast(),
            null(),
            &mut vars,
            null(),
        )
    };
    if ok == 0 {
        return Ok(None);
    }
    // Never pass the dialog's HIC to the writer thread. Ask the selected
    // driver for its opaque settings before releasing all chooser resources.
    let mut config = Config::from_fourcc(vars.fccHandler.to_le_bytes());
    let state = if config.is_uncompressed() {
        Ok(Vec::new())
    } else if vars.hic.is_null() {
        Err("VFW chooser returned no compressor".into())
    } else {
        compressor_state(vars.hic)
    };
    config.settings.quality = vars.lQ.try_into().ok();
    config.settings.key_interval = vars.lKey.max(0);
    unsafe { ICCompressorFree(&raw mut vars) };
    config.settings.state = state?;
    Ok(Some(config))
}

fn compressor_state(hic: HIC) -> Result<Vec<u8>, String> {
    let size = unsafe { ICSendMessage(hic, ICM_GETSTATE, 0, 0) };
    if size <= 0 {
        return Ok(Vec::new()); // Stateless driver or unsupported message.
    }
    if size as usize > MAX_METADATA {
        return Err(format!("Invalid VFW compressor state size: {size}"));
    }
    let mut state = vec![0; size as usize];
    let copied =
        unsafe { ICSendMessage(hic, ICM_GETSTATE, state.as_mut_ptr() as usize, state.len()) };
    if !(0..=size).contains(&copied) {
        return Err(format!("VFW ICM_GETSTATE failed ({copied})"));
    }
    // Drivers return either ICERR_OK for the full buffer or a byte count.
    if copied > 0 {
        state.truncate(copied as usize);
    }
    Ok(state)
}

struct Compressor {
    hic: HIC,
    active: bool,
}

impl Compressor {
    fn open(config: &Config) -> Result<Self, String> {
        let handler = u32::from_le_bytes(config.handler);
        let hic = unsafe { ICOpen(ICTYPE_VIDEO, handler, ICMODE_COMPRESS) };
        if hic.is_null() {
            return Err(format!(
                "VFW ICOpen failed for {}",
                String::from_utf8_lossy(&config.handler)
            ));
        }
        Ok(Self { hic, active: false })
    }

    fn configure(&self, info: &ICINFO, settings: &Settings) -> Result<(), String> {
        let matches = |field: &[u16], value: &str| {
            field
                .iter()
                .copied()
                .take_while(|&c| c != 0)
                .eq(value.encode_utf16())
        };
        let x264vfw =
            info.fccHandler == u32::from_le_bytes(*b"X264") && matches(&info.szName, "x264vfw");
        let xvid = info.fccHandler == u32::from_le_bytes(*b"XVID")
            && matches(&info.szName, "XVID")
            && matches(&info.szDescription, "Xvid MPEG-4 Codec");
        let mut state = if (x264vfw || xvid) && settings.state.is_empty() {
            compressor_state(self.hic)?
        } else {
            settings.state.clone()
        };
        if state.is_empty() {
            return Ok(());
        }
        // x264vfw CONFIG v4 has 26 32-bit fields and three UTF-16 buffers.
        // Only this ABI is known. The AVI writer needs exactly one packet per
        // input frame, including the first and last frames of a split volume.
        // Set b_zerolatency on this HIC only, leaving the user's defaults intact.
        const V4_SIZE: usize = 26 * 4 + (260 + 260 + 4096) * 2;
        let known_x264 = x264vfw && state.len() == V4_SIZE && state[..4] == 4i32.to_le_bytes();
        if known_x264 {
            // In File mode the codec writes elsewhere and returns no AVI packets.
            const OUTPUT_MODE: usize = 16 * 4 + 260 * 2;
            if state[OUTPUT_MODE..OUTPUT_MODE + 4] != 0i32.to_le_bytes() {
                return Err("x264vfw: choose VFW output mode instead of File for AVI.".into());
            }
            state[7 * 4..8 * 4].copy_from_slice(&1i32.to_le_bytes());
        } else if xvid {
            // Xvid copies its entire CONFIG regardless of the length parameter.
            // Reject a mismatch before restoring a chooser snapshot.
            let size = unsafe { ICSendMessage(self.hic, ICM_GETSTATE, 0, 0) };
            if size != state.len() as isize {
                return Err("Xvid configuration size changed".into());
            }
            // Known Xvid CONFIG layouts share this prefix up to the zone table.
            // B-VOPs would insert 0x7f placeholders and lose queued frames at close.
            const USE_BVOP: usize = 960;
            if matches!(state.len(), 3540 | 3552 | 10448)
                && state[USE_BVOP..USE_BVOP + 4] == 1i32.to_le_bytes()
            {
                state[USE_BVOP..USE_BVOP + 4].copy_from_slice(&0i32.to_le_bytes());
            }
        }
        let result =
            unsafe { ICSendMessage(self.hic, ICM_SETSTATE, state.as_ptr() as usize, state.len()) };
        if result < 0 || (known_x264 && result != V4_SIZE as isize) {
            return Err(format!("VFW ICM_SETSTATE failed ({result})"));
        }
        if xvid && compressor_state(self.hic)? != state {
            return Err("Xvid did not accept the recording settings".into());
        }
        Ok(())
    }

    fn default_quality(&self) -> u32 {
        let mut value = 7500u32;
        unsafe {
            ICSendMessage(
                self.hic,
                ICM_GETDEFAULTQUALITY,
                (&raw mut value) as usize,
                size_of::<u32>(),
            );
        }
        value
    }
}

impl Drop for Compressor {
    fn drop(&mut self) {
        unsafe {
            if self.active {
                ICSendMessage(self.hic, ICM_COMPRESS_END, 0, 0);
            }
            ICClose(self.hic);
        }
    }
}

/// One compression sequence on the AVI writer thread. Dropping it finishes
/// the sequence, including when a volume rolls over or a file write fails.
pub struct Encoder {
    compressor: Compressor,
    handler: [u8; 4],
    input: BITMAPINFOHEADER,
    output: Vec<BITMAPINFOHEADER>,
    format_len: usize,
    packet: Vec<u8>,
    previous: Option<Vec<u8>>,
    quality: u32,
    key_interval: i32,
    frame: i32,
}

impl Encoder {
    pub fn new(
        config: &Config,
        width: u32,
        height: u32,
        rate: u32,
        scale: u32,
    ) -> Result<Self, String> {
        let mut input = input_format(width, height)?;
        if config.is_uncompressed() || rate == 0 || scale == 0 {
            return Err("Invalid VFW encoder or frame rate".into());
        }
        let mut compressor = Compressor::open(config)?;
        let hic = compressor.hic;
        let settings = &config.settings;
        let mut info: ICINFO = unsafe { zeroed() };
        if unsafe { ICGetInfo(hic, &mut info, size_of::<ICINFO>() as u32) } <= 0 {
            return Err("VFW ICGetInfo failed".into());
        }
        compressor.configure(&info, settings)?;
        let quality = if info.dwFlags & VIDCF_QUALITY == 0 {
            0
        } else {
            settings
                .quality
                .unwrap_or_else(|| compressor.default_quality())
        };
        let src = (&raw mut input) as usize;
        let result = unsafe { ICSendMessage(hic, ICM_COMPRESS_QUERY, src, 0) } as i32;
        if result != 0 {
            return Err(format!(
                "VFW rejects {width}x{height} RGB24 input ({result})"
            ));
        }
        let size = unsafe { ICSendMessage(hic, ICM_COMPRESS_GET_FORMAT, src, 0) };
        let format_len = size as usize;
        if !(size_of::<BITMAPINFOHEADER>()..=MAX_METADATA).contains(&format_len) {
            return Err(format!("Invalid VFW output format size: {size}"));
        }
        // The driver may append private bytes to its DWORD-aligned header.
        let mut output = vec![
            unsafe { zeroed::<BITMAPINFOHEADER>() };
            format_len.div_ceil(size_of::<BITMAPINFOHEADER>())
        ];
        let dst = output.as_mut_ptr() as usize;
        let result = unsafe { ICSendMessage(hic, ICM_COMPRESS_GET_FORMAT, src, dst) };
        if result != 0
            || !(size_of::<BITMAPINFOHEADER>()..=format_len).contains(&(output[0].biSize as usize))
        {
            return Err(format!("Invalid VFW output format ({result})"));
        }
        let bytes = unsafe { ICSendMessage(hic, ICM_COMPRESS_GET_SIZE, src, dst) };
        if bytes <= 0 || bytes > i32::MAX as isize {
            return Err(format!("Invalid VFW maximum frame size: {bytes}"));
        }
        let key_interval = settings.key_interval;
        // Optional timing hint, with no callbacks and no known final frame count.
        let timing = ICCOMPRESSFRAMES {
            lpbiInput: &raw mut input,
            lpbiOutput: output.as_mut_ptr(),
            lQuality: quality as i32,
            lKeyRate: key_interval,
            dwRate: rate,
            dwScale: scale,
            ..unsafe { zeroed() }
        };
        unsafe {
            ICSendMessage(
                hic,
                ICM_COMPRESS_FRAMES_INFO,
                (&raw const timing) as usize,
                size_of::<ICCOMPRESSFRAMES>(),
            );
        }
        let result = unsafe { ICSendMessage(hic, ICM_COMPRESS_BEGIN, src, dst) };
        if result != 0 {
            return Err(format!("VFW ICM_COMPRESS_BEGIN failed ({result})"));
        }
        compressor.active = true;
        let needs_previous =
            info.dwFlags & (VIDCF_TEMPORAL | VIDCF_FASTTEMPORALC) == VIDCF_TEMPORAL;
        Ok(Self {
            compressor,
            handler: config.handler,
            input,
            output,
            format_len,
            packet: vec![0; bytes as usize],
            previous: needs_previous.then(Vec::new),
            quality,
            key_interval,
            frame: 0,
        })
    }

    pub fn handler(&self) -> [u8; 4] {
        self.handler
    }

    /// Complete strf payload, including the codec's private extension.
    pub fn format(&self) -> &[u8] {
        // The aligned storage was zero-filled to at least format_len bytes.
        unsafe { std::slice::from_raw_parts(self.output.as_ptr().cast(), self.format_len) }
    }

    pub fn max_frame_bytes(&self) -> u32 {
        self.packet.len() as u32
    }

    /// Accept a bottom-up 24-bit DIB with DWORD-aligned rows. The key flag
    /// comes from the driver, including key frames it inserts on scene changes.
    pub fn encode(&mut self, bgr: &[u8]) -> Result<(&[u8], bool), String> {
        if bgr.len() != self.input.biSizeImage as usize {
            return Err("Unexpected VFW input size".into());
        }
        let request_key =
            self.frame == 0 || (self.key_interval > 0 && self.frame % self.key_interval == 0);
        let (prev_format, prev) = match &self.previous {
            Some(data) if !request_key => (&self.input as *const _, data.as_ptr().cast()),
            _ => (null(), null()),
        };
        let mut flags = 0;
        let mut id = 0;
        // ICCompress overwrites biSizeImage with the actual encoded length.
        // Restore the available capacity before each call.
        self.output[0].biSizeImage = self.max_frame_bytes();
        let status = unsafe {
            ICCompress(
                self.compressor.hic,
                if request_key {
                    ICCOMPRESS_KEYFRAME as u32
                } else {
                    0
                },
                self.output.as_mut_ptr(),
                self.packet.as_mut_ptr().cast(),
                &self.input,
                bgr.as_ptr().cast(),
                &mut id,
                &mut flags,
                self.frame,
                0,
                self.quality,
                prev_format,
                prev,
            ) as i32
        };
        if status != ICERR_OK {
            return Err(format!("VFW ICCompress failed ({status})"));
        }
        let len = self.output[0].biSizeImage as usize;
        let key = flags & AVIIF_KEYFRAME != 0;
        if self.frame == 0 && (!key || len == 0) {
            return Err(
                "VFW produced no initial keyframe. Disable delayed frames in the codec.".into(),
            );
        }
        let data = self.packet.get(..len).ok_or("Invalid VFW packet length")?;
        if self.handler.eq_ignore_ascii_case(b"XVID") && data == [0x7f] {
            return Err("Xvid delayed a frame. Disable B-VOPs for AVI recording.".into());
        }
        if let Some(previous) = &mut self.previous {
            previous.clear();
            previous.extend_from_slice(bgr);
        }
        self.frame += 1;
        Ok((data, key))
    }
}
