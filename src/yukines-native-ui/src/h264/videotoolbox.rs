//! A fresh compression session per AVI volume. Only the disk writer owns it.
use block2::RcBlock;
use objc2_core_foundation::{CFBoolean, CFDictionary, CFNumber, CFRetained};
use objc2_core_media::{
    kCMVideoCodecType_H264, CMSampleBuffer, CMTime, CMVideoFormatDescriptionGetDimensions,
    CMVideoFormatDescriptionGetH264ParameterSetAtIndex,
};
use objc2_core_video::{
    kCVPixelBufferPixelFormatTypeKey, kCVPixelFormatType_32BGRA, CVPixelBuffer,
    CVPixelBufferGetBaseAddress, CVPixelBufferGetBytesPerRow, CVPixelBufferGetHeight,
    CVPixelBufferGetPixelFormatType, CVPixelBufferGetWidth, CVPixelBufferLockBaseAddress,
    CVPixelBufferLockFlags, CVPixelBufferPool, CVPixelBufferUnlockBaseAddress,
};
use objc2_video_toolbox::{
    kVTCompressionPropertyKey_AllowFrameReordering, kVTCompressionPropertyKey_AverageBitRate,
    kVTCompressionPropertyKey_ExpectedFrameRate, kVTCompressionPropertyKey_MaxKeyFrameInterval,
    kVTCompressionPropertyKey_RealTime, VTCompressionSession, VTEncodeInfoFlags,
    VTSessionSetProperty,
};
use std::ptr::{self, NonNull};
use std::sync::mpsc;

fn check(status: i32, operation: &str) -> Result<(), String> {
    if status == 0 {
        Ok(())
    } else {
        Err(format!("VideoToolbox H.264: {operation} failed ({status})"))
    }
}

pub struct Encoder {
    session: CFRetained<VTCompressionSession>,
    size: (usize, usize),
    rate: i32,
    scale: i64,
    timestamp: i64,
    packet: Vec<u8>,
}

impl Drop for Encoder {
    fn drop(&mut self) {
        // The session owns any outstanding input buffers and copied blocks.
        unsafe { self.session.invalidate() };
    }
}

impl Encoder {
    pub fn new(width: u32, height: u32, rate: u32, scale: u32) -> Result<Self, String> {
        if width == 0
            || height == 0
            || width % 2 != 0
            || height % 2 != 0
            || width
                .checked_mul(height)
                .and_then(|n| n.checked_mul(4))
                .is_none()
            || rate == 0
            || rate > i32::MAX as u32
            || scale == 0
        {
            return Err("Invalid H.264 dimensions or frame rate".into());
        }
        let mut session = ptr::null_mut();
        // Supply only the source format. VideoToolbox chooses the system encoder
        // and allocates compatible pixel buffers, including any row padding.
        unsafe {
            let attributes = CFDictionary::from_slices(
                &[kCVPixelBufferPixelFormatTypeKey],
                &[&*CFNumber::new_i32(kCVPixelFormatType_32BGRA as i32)],
            );
            check(
                VTCompressionSession::create(
                    None,
                    width as i32,
                    height as i32,
                    kCMVideoCodecType_H264,
                    None,
                    Some(attributes.as_opaque()),
                    None,
                    None,
                    ptr::null_mut(),
                    NonNull::from(&mut session),
                ),
                "create session",
            )?;
        }
        let session = NonNull::new(session).ok_or("Missing H.264 compression session")?;
        let encoder = Self {
            // Create returns a +1 reference. Drop invalidates it before releasing it.
            session: unsafe { CFRetained::from_raw(session) },
            size: (width as usize, height as usize),
            rate: rate as i32,
            scale: i64::from(scale),
            timestamp: 0,
            packet: Vec::new(),
        };
        let fps = f64::from(rate) / f64::from(scale);
        let bitrate = (f64::from(width * height) * fps * 0.5).clamp(1_000_000.0, 32_000_000.0);
        // AVI pairs each video packet with its PCM. B-frames would change the
        // decode order and delay the last frames at a volume boundary.
        unsafe {
            let set = |key, value: &objc2_core_foundation::CFType| {
                check(
                    VTSessionSetProperty(&encoder.session, key, Some(value)),
                    "configure session",
                )
            };
            set(
                kVTCompressionPropertyKey_AllowFrameReordering,
                CFBoolean::new(false),
            )?;
            set(kVTCompressionPropertyKey_RealTime, CFBoolean::new(true))?;
            set(
                kVTCompressionPropertyKey_ExpectedFrameRate,
                &CFNumber::new_f64(fps),
            )?;
            set(
                kVTCompressionPropertyKey_MaxKeyFrameInterval,
                &CFNumber::new_i32((fps * 2.0).round() as i32),
            )?;
            set(
                kVTCompressionPropertyKey_AverageBitRate,
                &CFNumber::new_i32(bitrate as i32),
            )?;
            check(
                encoder.session.prepare_to_encode_frames(),
                "prepare session",
            )?;
        }
        Ok(encoder)
    }

    fn pixel_buffer(&self, rgba: &[u8]) -> Result<CFRetained<CVPixelBuffer>, String> {
        let (width, height) = self.size;
        if rgba.len() != width * height * 4 {
            return Err("Unexpected H.264 RGBA frame size".into());
        }
        let mut buffer = ptr::null_mut();
        // Each submission gets a new reference from the pool. A buffer still
        // retained by the encoder cannot be reused for the next input frame.
        let buffer = unsafe {
            let pool = self
                .session
                .pixel_buffer_pool()
                .ok_or("Missing H.264 pixel buffer pool")?;
            check(
                CVPixelBufferPool::create_pixel_buffer(None, &pool, NonNull::from(&mut buffer)),
                "allocate frame",
            )?;
            CFRetained::from_raw(NonNull::new(buffer).ok_or("Missing H.264 pixel buffer")?)
        };
        if CVPixelBufferGetPixelFormatType(&buffer) != kCVPixelFormatType_32BGRA
            || CVPixelBufferGetWidth(&buffer) != width
            || CVPixelBufferGetHeight(&buffer) != height
        {
            return Err("Unexpected H.264 input pixel format or dimensions".into());
        }
        // The base address is writable only while locked. Fill the active
        // pixels of each BGRA row without reading uninitialized padding.
        unsafe {
            let flags = CVPixelBufferLockFlags::empty();
            check(CVPixelBufferLockBaseAddress(&buffer, flags), "lock frame")?;
            let base = CVPixelBufferGetBaseAddress(&buffer).cast::<u8>();
            let stride = CVPixelBufferGetBytesPerRow(&buffer);
            if base.is_null() || stride < width * 4 {
                CVPixelBufferUnlockBaseAddress(&buffer, flags);
                return Err("Invalid H.264 pixel buffer layout".into());
            }
            for (y, row) in rgba.chunks_exact(width * 4).enumerate() {
                let dst = base.add(y * stride).cast::<[u8; 4]>();
                for (x, pixel) in row.chunks_exact(4).enumerate() {
                    dst.add(x).write([pixel[2], pixel[1], pixel[0], 255]);
                }
            }
            check(
                CVPixelBufferUnlockBaseAddress(&buffer, flags),
                "unlock frame",
            )?;
        }
        Ok(buffer)
    }

    pub fn encode(&mut self, rgba: &[u8]) -> Result<(&[u8], bool), String> {
        let buffer = self.pixel_buffer(rgba)?;
        let size = self.size;
        let (tx, rx) = mpsc::channel();
        // The callback can run on a system thread. Copy all borrowed CoreMedia
        // data inside the callback and send only owned bytes back to the writer.
        let output = RcBlock::new(
            move |status: i32, flags: VTEncodeInfoFlags, sample: *mut CMSampleBuffer| {
                let result = check(status, "encode frame").and_then(|()| {
                    if flags.contains(VTEncodeInfoFlags::FrameDropped) || sample.is_null() {
                        return Err("VideoToolbox dropped an H.264 frame".into());
                    }
                    annex_b(unsafe { &*sample }, size)
                });
                let _ = tx.send(result);
            },
        );
        unsafe {
            let pts = CMTime::new(self.timestamp, self.rate);
            let duration = CMTime::new(self.scale, self.rate);
            check(
                self.session.encode_frame_with_output_handler(
                    &buffer,
                    pts,
                    duration,
                    None,
                    ptr::null_mut(),
                    RcBlock::as_ptr(&output),
                ),
                "submit frame",
            )?;
            // Finish this exact timestamp before testing the AVI volume budget.
            check(self.session.complete_frames(pts), "complete frame")?;
        }
        let (packet, key) = rx.try_recv().map_err(|_| "Missing H.264 output frame")??;
        if self.timestamp == 0 && !key {
            return Err("H.264 volume must start with an IDR frame".into());
        }
        self.timestamp += self.scale;
        self.packet = packet;
        Ok((&self.packet, key))
    }
}

const START_CODE: &[u8] = &[0, 0, 0, 1];

/// CoreMedia stores length-prefixed NAL units and separate decoder parameters.
/// AVI carries start codes and in-band parameter sets for independent seeking.
fn annex_b(sample: &CMSampleBuffer, size: (usize, usize)) -> Result<(Vec<u8>, bool), String> {
    let format = unsafe { sample.format_description() }.ok_or("Missing H.264 format")?;
    let dims = unsafe { CMVideoFormatDescriptionGetDimensions(&format) };
    if (dims.width as usize, dims.height as usize) != size {
        return Err("VideoToolbox changed the H.264 frame dimensions".into());
    }
    let mut count = 0;
    let mut prefix = 0;
    unsafe {
        check(
            CMVideoFormatDescriptionGetH264ParameterSetAtIndex(
                &format,
                0,
                ptr::null_mut(),
                ptr::null_mut(),
                &mut count,
                &mut prefix,
            ),
            "read AVC configuration",
        )?;
    }
    if !matches!(prefix, 1 | 2 | 4) || count < 2 {
        return Err("Invalid H.264 decoder configuration".into());
    }
    let data = unsafe { sample.data_buffer() }.ok_or("Missing H.264 data")?;
    let mut bytes = vec![0u8; unsafe { data.data_length() }];
    if bytes.is_empty() {
        return Err("Empty H.264 frame".into());
    }
    let dest = NonNull::from(bytes.as_mut_slice()).cast();
    // A CMBlockBuffer can span multiple noncontiguous blocks.
    unsafe { check(data.copy_data_bytes(0, bytes.len(), dest), "read packet")? };
    let mut rest = bytes.as_slice();
    let mut packet = Vec::with_capacity(bytes.len());
    let mut key = false;
    while !rest.is_empty() {
        let (length, payload) = rest
            .split_at_checked(prefix as usize)
            .ok_or("Truncated H.264 NAL length")?;
        let length = length
            .iter()
            .fold(0usize, |n, &byte| (n << 8) | usize::from(byte));
        let (nal, remaining) = payload
            .split_at_checked(length)
            .ok_or("Truncated H.264 NAL unit")?;
        key |= nal.first().ok_or("Empty H.264 NAL unit")? & 0x1f == 5;
        packet.extend_from_slice(START_CODE);
        packet.extend_from_slice(nal);
        rest = remaining;
    }
    if key {
        let mut headers = Vec::new();
        for index in 0..count {
            let mut ptr = ptr::null();
            let mut len = 0;
            // The parameter-set bytes are borrowed from the retained format.
            unsafe {
                check(
                    CMVideoFormatDescriptionGetH264ParameterSetAtIndex(
                        &format,
                        index,
                        &mut ptr,
                        &mut len,
                        ptr::null_mut(),
                        ptr::null_mut(),
                    ),
                    "read parameter set",
                )?;
                if ptr.is_null() || len == 0 {
                    return Err("Missing H.264 parameter set".into());
                }
                headers.extend_from_slice(START_CODE);
                headers.extend_from_slice(std::slice::from_raw_parts(ptr, len));
            }
        }
        headers.extend_from_slice(&packet);
        packet = headers;
    }
    Ok((packet, key))
}
