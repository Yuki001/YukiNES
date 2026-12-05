//! AVI writer header/layout checks (P1, T03).

use std::io::{Read, Seek, SeekFrom};

use yukines_core::media::AviWriter;
use yukines_tests::TempDirGuard;

#[test]
fn writes_valid_header() {
    let dir = TempDirGuard::new("avi");
    let path = dir.join("yukines_test.avi");

    let fb = vec![0xFF80_4020u32; 256 * 240];
    {
        let mut avi = AviWriter::new(&path, 256, 240, 60).unwrap();
        avi.write_frame(&fb, 256, 240).unwrap();
        avi.write_frame(&fb, 256, 240).unwrap();
        avi.finish().unwrap();
    }

    let mut file = std::fs::File::open(&path).unwrap();
    let mut header = [0u8; 56];
    file.read_exact(&mut header).unwrap();
    assert_eq!(&header[0..4], b"RIFF");
    let riff_size = u32::from_le_bytes([header[4], header[5], header[6], header[7]]);
    assert_eq!(riff_size as u64, file.metadata().unwrap().len() - 8);
    assert_eq!(&header[8..12], b"AVI ");

    file.seek(SeekFrom::Start(48)).unwrap(); // avih.dwTotalFrames
    let mut frames = [0u8; 4];
    file.read_exact(&mut frames).unwrap();
    assert_eq!(u32::from_le_bytes(frames), 2);
}

#[test]
fn frame_layout_is_bottom_up_bgr() {
    let dir = TempDirGuard::new("avi_frame");
    let path = dir.join("frame.avi");
    // 1x2 image: top pixel red, bottom pixel blue.
    let fb = vec![0xFFFF_0000u32, 0xFF00_00FFu32];
    {
        let mut avi = AviWriter::new(&path, 1, 2, 60).unwrap();
        avi.write_frame(&fb, 1, 2).unwrap();
        avi.finish().unwrap();
    }

    let bytes = std::fs::read(&path).unwrap();
    // Locate the first '00dc' chunk and read its payload (bottom row first).
    let pos = bytes
        .windows(4)
        .position(|w| w == b"00dc")
        .expect("video chunk present");
    let payload = &bytes[pos + 8..pos + 8 + 6];
    assert_eq!(payload, &[0xFF, 0x00, 0x00, 0x00, 0x00, 0xFF]);
}

#[test]
fn dropping_writer_finalizes_file() {
    let dir = TempDirGuard::new("avi_drop");
    let path = dir.join("drop.avi");
    {
        let mut avi = AviWriter::new(&path, 2, 2, 50).unwrap();
        avi.write_frame(&[0xFF00_0000u32; 4], 2, 2).unwrap();
    }
    let bytes = std::fs::read(&path).unwrap();
    let riff_size = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
    assert_eq!(riff_size as u64, bytes.len() as u64 - 8);
    assert_eq!(&bytes[48..52], &1u32.to_le_bytes());
    assert!(bytes.windows(4).any(|w| w == b"idx1"));
}
