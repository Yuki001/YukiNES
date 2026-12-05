//! IPS / UPS / BPS soft-patch codecs (P1, T02).
//!
//! Ports `RomPatcherTests.Ips_AppliesRecordsAndRle`, `Ips_TruncateShrinks`,
//! `Ups_XorDiff`, `Bps_TargetReadOnly` and `Bps_SourceReadCopiesFromSource`
//! one-to-one, including the synthetic patch byte streams.

use yukines_core::rom::patcher::{apply_bps, apply_ips, apply_ups, crc32};

fn write_varint(dst: &mut Vec<u8>, mut value: u32) {
    loop {
        let x = (value & 0x7F) as u8;
        value >>= 7;
        if value == 0 {
            dst.push(x | 0x80);
            break;
        }
        dst.push(x);
        value -= 1;
    }
}

#[test]
fn ips_applies_records_and_rle() {
    let rom = [1u8, 2, 3, 4, 5, 6, 7, 8];
    // record @2: two bytes {0xAA, 0xBB}; RLE @6: 2 x 0xCC; EOF
    let patch = [
        b'P', b'A', b'T', b'C', b'H', 0, 0, 2, 0, 2, 0xAA, 0xBB, 0, 0, 6, 0, 0, 0, 2, 0xCC, b'E',
        b'O', b'F',
    ];
    let out = apply_ips(&rom, &patch).expect("IPS applies");
    assert_eq!(out, vec![1, 2, 0xAA, 0xBB, 5, 6, 0xCC, 0xCC]);
}

#[test]
fn ips_truncate_shrinks() {
    let rom = [1u8, 2, 3, 4];
    let patch = [b'P', b'A', b'T', b'C', b'H', b'E', b'O', b'F', 0, 0, 2];
    assert_eq!(apply_ips(&rom, &patch).unwrap(), vec![1, 2]);
}

#[test]
fn ups_xor_diff() {
    let rom = [10u8, 20, 30, 40];
    let target = [10u8, 21, 31, 40];
    // one XOR record at offset 1: relative offset 1, xor bytes 20^21, 30^31,
    // terminator 0
    let mut patch = vec![b'U', b'P', b'S', b'1'];
    write_varint(&mut patch, rom.len() as u32);
    write_varint(&mut patch, target.len() as u32);
    write_varint(&mut patch, 1); // relative offset: first hunk encodes absolute position 1
    patch.push(20 ^ 21);
    patch.push(30 ^ 31);
    patch.push(0x00); // literal 0x00 terminates the XOR hunk
    patch.extend_from_slice(&[0u8; 12]); // fake CRCs
    let out = apply_ups(&rom, &patch).expect("UPS applies");
    assert_eq!(&out[..4], &target);
}

#[test]
fn bps_target_read_only() {
    let rom = [0xAAu8, 0xAA, 0xAA, 0xAA];
    let target = [1u8, 2, 3, 4];
    let mut patch = vec![b'B', b'P', b'S', b'1'];
    write_varint(&mut patch, rom.len() as u32);
    write_varint(&mut patch, target.len() as u32);
    write_varint(&mut patch, 0); // metadata size
    // one TargetRead action: length 4 -> ((4-1)<<2)|1 = 13
    write_varint(&mut patch, 13);
    patch.extend_from_slice(&target);
    patch.extend_from_slice(&[0u8; 12]); // fake CRCs
    assert_eq!(apply_bps(&rom, &patch).unwrap(), target.to_vec());
}

#[test]
fn bps_source_read_copies_from_source() {
    let rom = [9u8, 8, 7];
    let mut patch = vec![b'B', b'P', b'S', b'1'];
    write_varint(&mut patch, 3); // source size
    write_varint(&mut patch, 3); // target size
    write_varint(&mut patch, 0); // metadata
    // SourceRead action, length 3 -> ((3-1)<<2)|0 = 8
    write_varint(&mut patch, 8);
    patch.extend_from_slice(&[0u8; 12]);
    assert_eq!(apply_bps(&rom, &patch).unwrap(), rom.to_vec());
}

#[test]
fn patch_headers_are_validated() {
    assert!(apply_ips(&[1, 2, 3], b"NOTIPS!!").is_err());
    assert!(apply_ups(&[1, 2, 3], b"NOPE").is_err());
    assert!(apply_bps(&[1, 2, 3], b"NOPE").is_err());
    // Truncated IPS record body must fail instead of panicking.
    let patch = [b'P', b'A', b'T', b'C', b'H', 0, 0, 0, 0, 4, 0xAA];
    assert!(apply_ips(&[0u8; 16], &patch).is_err());
}

#[test]
fn crc32_matches_reference_vectors() {
    assert_eq!(crc32(&[b"123456789"]), 0xCBF4_3926);
    assert_eq!(crc32(&[b""]), 0);
    assert_eq!(
        crc32(&[b"1234", b"56789"]),
        crc32(&[b"123456789"]),
        "chained parts must equal the concatenated payload"
    );
}
