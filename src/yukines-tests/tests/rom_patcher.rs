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

mod vcdiff {
    use super::write_varint;
    use std::fs;
    use yukines_core::rom::patcher::{apply_vcdiff, find_auto_patches, try_auto_patch};
    use yukines_tests::TempDirGuard;

    const HEADER: &[u8] = &[0xd6, 0xc3, 0xc4, 0, 0];

    fn integer(out: &mut Vec<u8>, n: usize) {
        if n >= 128 {
            integer(out, n >> 7);
            *out.last_mut().unwrap() |= 128;
        }
        out.push((n & 127) as u8);
    }

    fn window(segment: &[u8], size: usize, data: &[u8], inst: &[u8], addr: &[u8]) -> Vec<u8> {
        let mut delta = Vec::new();
        integer(&mut delta, size);
        delta.push(0);
        for section in [data, inst, addr] {
            integer(&mut delta, section.len());
        }
        delta.extend_from_slice(data);
        delta.extend_from_slice(inst);
        delta.extend_from_slice(addr);
        let mut result = segment.to_vec();
        integer(&mut result, delta.len());
        result.extend(delta);
        result
    }

    #[test]
    fn compound_instructions_overlap_run_and_prior_window() {
        let mut patch = HEADER.to_vec();
        // ADD 1 + COPY 4, COPY 4 + ADD 1, RUN 3, then repeat the last pair.
        patch.extend(window(
            &[1, 4, 1],
            19,
            b"+-!",
            &[163, 247, 0, 3, 19, 6],
            &[0, 0, 15],
        ));
        patch.extend(window(&[2, 4, 1], 4, &[], &[20], &[0]));
        assert_eq!(
            apply_vcdiff(b"_abcd", &patch).unwrap(),
            b"+abcdabcd-!!!!!!!!!abcd"
        );
        assert_eq!(
            yukines_bridge::tools::apply_patch(3, b"_abcd", &patch)
                .unwrap()
                .len(),
            23
        );
        assert!(yukines_bridge::tools::apply_patch(4, &[], &[])
            .unwrap_err()
            .to_string()
            .contains("VCDIFF"));
    }

    #[test]
    fn self_here_all_near_and_same_banks_and_window_reset() {
        let mut source = vec![0; 600];
        let mut inst = Vec::new();
        let mut addr = Vec::new();
        // Four initial addresses seed all NEAR slots, including all three SAME banks.
        for (mode, value) in [
            (0, 1),
            (0, 258),
            (0, 515),
            (1, 599),
            (2, 1),
            (3, 1),
            (4, 1),
            (5, 1),
            (6, 1),
            (7, 2),
            (8, 3),
        ] {
            inst.extend([19 + 16 * mode, 1]);
            integer(&mut addr, value);
        }
        for (i, pos) in [1, 258, 515, 4, 2, 259, 516, 5].into_iter().enumerate() {
            source[pos] = b'A' + i as u8;
        }
        let mut patch = HEADER.to_vec();
        patch.extend(window(&[1, 0x84, 88, 0], 11, &[], &inst, &addr));
        patch.extend(window(&[1, 1, 0], 2, &[], &[51, 1, 115, 1], &[0, 1]));
        assert_eq!(apply_vcdiff(&source, &patch).unwrap(), b"ABCDEFGHABC\0\0");
    }

    #[test]
    fn compound_opcodes_cover_each_size_and_mode() {
        for opcode in 163u8..=255 {
            let (mode, literals, copied) = match opcode {
                163..=234 => (
                    (opcode - 163) / 12,
                    (opcode - 163) % 12 / 3 + 1,
                    (opcode - 163) % 3 + 4,
                ),
                235..=246 => (6 + (opcode - 235) / 4, (opcode - 235) % 4 + 1, 4),
                _ => (opcode - 247, 1, 4),
            };
            let data = vec![b'X'; literals.into()];
            let mut expected = vec![b'Y'; copied.into()];
            if opcode >= 247 {
                expected.extend_from_slice(&data);
            } else {
                expected.splice(0..0, data.iter().copied());
            }
            let address = if mode == 1 {
                6 + if opcode >= 247 { 0 } else { literals }
            } else {
                0
            };
            let encoded = window(&[1, 6, 0], expected.len(), &data, &[opcode], &[address]);
            assert_eq!(
                apply_vcdiff(b"YYYYYY", &[HEADER, &encoded].concat()).unwrap(),
                expected,
                "opcode {opcode}"
            );
        }
    }

    #[test]
    fn custom_table_delta_changes_run_to_add_and_reassigns_same_mode() {
        for framed in [false, true] {
            let mut patch = HEADER.to_vec();
            patch[4] = 2;
            let mut table = vec![1, 6];
            if framed {
                table.extend_from_slice(HEADER);
            }
            // Replace the first type with ADD and copy the remaining 1535 bytes.
            table.extend(window(
                &[1, 0x8c, 0, 0],
                1536,
                &[1],
                &[2, 19, 0x8b, 127],
                &[1],
            ));
            integer(&mut patch, table.len());
            patch.extend(table);
            // With one NEAR slot, mode 3 is SAME bank zero.
            patch.extend(window(&[1, 4, 0], 6, b"ab", &[0, 2, 68], &[0]));
            assert_eq!(apply_vcdiff(b"test", &patch).unwrap(), b"abtest");
        }
    }

    #[test]
    fn application_header_and_adler_are_checked_before_returning_output() {
        let mut patch = vec![
            0xd6, 0xc3, 0xc4, 0, 4, 2, 42, 0, 4, 13, 3, 0, 3, 1, 0, 0x02, 0x4d, 0x01, 0x27, b'a',
            b'b', b'c', 4,
        ];
        assert_eq!(apply_vcdiff(&[], &patch).unwrap(), b"abc");
        for end in 0..patch.len() {
            assert!(apply_vcdiff(&[], &patch[..end]).is_err(), "prefix {end}");
        }
        patch[15] ^= 1;
        assert!(apply_vcdiff(&[], &patch)
            .unwrap_err()
            .to_string()
            .contains("Adler"));
    }

    #[test]
    fn secondary_codec_is_required_only_for_flagged_sections() {
        for id in [1, 2, 16, 99] {
            let mut patch = vec![0xd6, 0xc3, 0xc4, 0, 1, id];
            patch.extend(window(&[0], 1, b"a", &[2], &[]));
            assert_eq!(apply_vcdiff(&[], &patch).unwrap(), b"a");
            if matches!(id, 16 | 99) {
                for bit in [1, 2, 4] {
                    patch[9] = bit;
                    let error = apply_vcdiff(&[], &patch).unwrap_err().to_string();
                    assert!(
                        error.contains("secondary compressor") && error.contains(&id.to_string())
                    );
                }
            }
        }
    }
    fn xorshift32(mut state: u32, count: usize) -> Vec<u32> {
        let mut out = Vec::with_capacity(count);
        for _ in 0..count {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            out.push(state);
        }
        out
    }

    fn comp_window(size: usize, ind: u8, data: &[u8], inst: &[u8], addr: &[u8]) -> Vec<u8> {
        let mut delta = Vec::new();
        integer(&mut delta, size);
        delta.push(ind);
        for section in [data, inst, addr] {
            integer(&mut delta, section.len());
        }
        delta.extend_from_slice(data);
        delta.extend_from_slice(inst);
        delta.extend_from_slice(addr);
        let mut out = vec![0];
        integer(&mut out, delta.len());
        out.extend(delta);
        out
    }

    fn with_xz_crc(mut hdr: Vec<u8>) -> Vec<u8> {
        let crc = yukines_core::rom::patcher::crc32(&[&hdr]);
        hdr.extend_from_slice(&crc.to_le_bytes());
        hdr
    }

    #[test]
    fn secondary_codec_decodes_djw_and_lzma_and_checks_integrity() {
    const EMB_DJW_MG: &[u8] = &[
        214, 195, 196, 0, 1, 1, 4, 133, 10, 137, 48, 1, 132, 113, 11, 3, 255, 209, 191,
        197, 137, 40, 132, 136, 196, 162, 0, 26, 140, 91, 57, 208, 135, 129, 6, 23, 111,
        18, 85, 88, 168, 32, 172, 13, 113, 72, 212, 205, 75, 49, 68, 117, 97, 30, 217,
        10, 230, 188, 38, 201, 120, 89, 102, 64, 32, 12, 209, 20, 70, 181, 221, 145, 44,
        204, 32, 125, 96, 180, 15, 59, 217, 98, 111, 5, 20, 113, 133, 114, 143, 184, 93,
        170, 12, 36, 173, 28, 120, 7, 177, 161, 167, 74, 9, 222, 241, 242, 107, 85, 13,
        219, 155, 34, 134, 21, 21, 221, 177, 201, 164, 84, 156, 26, 146, 234, 97, 49,
        20, 75, 90, 103, 214, 89, 79, 116, 170, 241, 119, 110, 43, 16, 147, 20, 108,
        231, 21, 202, 163, 81, 186, 23, 42, 72, 11, 111, 201, 133, 104, 138, 166, 58,
        239, 61, 24, 100, 165, 34, 18, 167, 105, 83, 41, 65, 15, 159, 126, 115, 64, 51,
        24, 57, 180, 10, 151, 81, 225, 132, 149, 193, 179, 235, 54, 179, 13, 15, 102,
        226, 202, 91, 89, 39, 34, 7, 95, 105, 35, 105, 72, 181, 131, 174, 71, 247, 147,
        126, 202, 200, 74, 137, 119, 58, 139, 33, 137, 171, 135, 118, 65, 177, 43, 151,
        44, 107, 37, 189, 136, 40, 48, 198, 46, 175, 231, 236, 133, 33, 138, 98, 75,
        231, 77, 154, 191, 120, 16, 61, 92, 77, 207, 202, 147, 113, 230, 53, 11, 39,
        183, 71, 228, 102, 38, 75, 37, 100, 61, 107, 37, 217, 114, 0, 223, 35, 221, 58,
        28, 181, 170, 38, 17, 184, 1, 61, 216, 212, 229, 151, 246, 72, 56, 169, 86, 236,
        66, 134, 2, 193, 10, 57, 60, 47, 90, 134, 120, 26, 142, 119, 230, 61, 201, 208,
        37, 7, 122, 80, 20, 154, 87, 235, 55, 111, 11, 11, 25, 27, 30, 91, 128, 128,
        175, 211, 225, 239, 63, 177, 232, 3, 138, 194, 133, 209, 201, 207, 80, 180, 252,
        9, 245, 236, 36, 38, 221, 245, 46, 154, 232, 14, 244, 185, 208, 186, 83, 34, 86,
        201, 228, 20, 208, 75, 51, 95, 124, 244, 70, 69, 200, 147, 72, 80, 6, 3, 95, 11,
        185, 235, 72, 62, 72, 107, 132, 153, 167, 216, 138, 168, 131, 104, 98, 250, 86,
        202, 79, 251, 98, 189, 141, 160, 188, 215, 55, 228, 182, 166, 249, 69, 74, 237,
        42, 55, 222, 51, 209, 89, 243, 180, 165, 220, 102, 213, 148, 231, 196, 220, 30,
        66, 180, 92, 158, 41, 52, 46, 212, 235, 21, 55, 100, 143, 205, 141, 43, 175,
        104, 181, 152, 154, 167, 44, 122, 156, 193, 249, 213, 48, 246, 137, 245, 131,
        72, 79, 216, 212, 113, 244, 104, 114, 154, 138, 142, 246, 96, 172, 35, 158, 4,
        21, 91, 199, 129, 24, 31, 170, 164, 160, 194, 123, 148, 221, 67, 30, 230, 236,
        150, 48, 11, 34, 212, 180, 135, 184, 209, 90, 184, 42, 9, 83, 128, 188, 189,
        195, 198, 148, 111, 122, 219, 156, 116, 163, 155, 137, 242, 60, 68, 194, 216, 8,
        55, 202, 32, 236, 249, 188, 83, 208, 192, 115, 19, 12, 63, 27, 214, 120, 192,
        131, 124, 181, 236, 0, 65, 235, 50, 123, 78, 163, 66, 48, 252, 192, 218, 85,
        218, 239, 38, 58, 198, 114, 193, 57, 103, 71, 196, 114, 192, 131, 105, 188, 146,
        247, 110, 20, 228, 132, 130, 13, 187, 239, 56, 218, 121, 66, 88, 73, 96, 60, 52,
        40, 105, 38, 166, 40, 197, 163, 247, 217, 165, 63, 123, 207, 150, 177, 57, 231,
        208, 216, 4, 2, 80, 170, 193, 7, 32, 3, 181, 217, 31, 107, 185, 15, 1, 1, 130,
        92, 36, 1, 129, 79, 20, 1, 132, 125, 95, 129, 111,
    ];
    const EMB_DJW_1G: &[u8] = &[
        214, 195, 196, 0, 1, 1, 4, 134, 14, 137, 48, 1, 133, 117, 11, 3, 255, 209, 191,
        197, 137, 40, 0, 100, 98, 0, 24, 28, 2, 11, 2, 211, 18, 65, 237, 36, 21, 64, 65,
        230, 148, 87, 148, 67, 200, 4, 197, 216, 82, 167, 37, 198, 202, 27, 68, 149, 36,
        74, 115, 14, 16, 160, 24, 72, 131, 36, 71, 218, 25, 35, 21, 166, 24, 3, 106, 60,
        224, 200, 17, 104, 20, 230, 210, 121, 71, 1, 131, 208, 81, 164, 156, 71, 216, 8,
        170, 53, 7, 84, 113, 45, 0, 118, 22, 66, 3, 140, 213, 154, 33, 64, 60, 118, 152,
        24, 198, 152, 228, 206, 91, 141, 48, 112, 148, 81, 230, 44, 183, 74, 33, 197,
        160, 213, 22, 81, 109, 44, 166, 28, 82, 174, 144, 19, 24, 51, 235, 132, 130, 2,
        105, 43, 136, 23, 220, 81, 32, 173, 66, 18, 115, 47, 180, 100, 216, 50, 169,
        153, 243, 146, 81, 136, 28, 32, 14, 9, 138, 144, 213, 200, 106, 163, 60, 33,
        192, 66, 204, 144, 70, 136, 10, 100, 13, 103, 84, 83, 40, 164, 176, 134, 88, 15,
        144, 181, 80, 42, 139, 28, 3, 94, 73, 45, 5, 130, 90, 73, 108, 157, 19, 220, 90,
        103, 0, 1, 214, 74, 175, 133, 97, 152, 89, 41, 149, 133, 68, 51, 3, 17, 147, 84,
        27, 1, 152, 19, 210, 24, 66, 13, 97, 24, 98, 134, 20, 244, 158, 89, 7, 37, 85,
        208, 49, 15, 185, 151, 72, 58, 71, 189, 194, 212, 113, 77, 141, 131, 16, 82, 96,
        57, 22, 148, 24, 235, 57, 145, 28, 66, 202, 160, 161, 70, 121, 171, 184, 32,
        146, 0, 105, 44, 214, 6, 17, 174, 133, 194, 208, 90, 98, 48, 197, 10, 27, 33,
        165, 114, 74, 41, 76, 181, 2, 74, 19, 110, 24, 162, 78, 11, 0, 132, 243, 136,
        57, 237, 161, 101, 92, 107, 131, 40, 5, 222, 2, 230, 129, 83, 204, 97, 162, 56,
        65, 20, 43, 164, 29, 229, 94, 82, 139, 36, 4, 92, 67, 44, 133, 242, 210, 80,
        139, 176, 53, 192, 99, 103, 45, 33, 84, 73, 230, 144, 0, 136, 0, 141, 36, 83,
        94, 59, 225, 45, 113, 26, 106, 136, 161, 1, 4, 115, 9, 40, 16, 78, 32, 15, 181,
        25, 47, 246, 27, 106, 44, 121, 199, 113, 86, 158, 45, 150, 186, 251, 44, 233,
        220, 119, 87, 92, 233, 255, 243, 94, 108, 165, 190, 27, 206, 239, 37, 189, 222,
        211, 138, 113, 239, 114, 215, 221, 33, 205, 213, 90, 127, 113, 166, 121, 107,
        41, 169, 175, 148, 74, 44, 55, 142, 56, 79, 73, 189, 215, 91, 214, 12, 171, 157,
        24, 238, 157, 53, 158, 26, 99, 189, 49, 182, 210, 234, 124, 101, 247, 95, 207,
        31, 175, 159, 150, 194, 238, 231, 245, 55, 202, 127, 251, 158, 60, 199, 42, 251,
        189, 154, 79, 252, 179, 149, 122, 95, 235, 171, 189, 180, 222, 201, 181, 174,
        50, 123, 202, 249, 244, 81, 82, 122, 121, 247, 181, 74, 186, 189, 164, 243, 250,
        30, 255, 166, 54, 115, 235, 45, 239, 245, 119, 122, 117, 231, 116, 242, 221,
        109, 156, 219, 115, 232, 121, 238, 155, 227, 249, 165, 157, 25, 198, 234, 43,
        188, 85, 111, 143, 125, 156, 212, 211, 221, 227, 140, 211, 71, 142, 251, 167,
        124, 87, 168, 165, 189, 30, 111, 24, 183, 223, 180, 87, 26, 105, 199, 63, 211,
        58, 231, 166, 62, 90, 207, 189, 173, 112, 95, 40, 37, 157, 244, 126, 140, 111,
        156, 186, 227, 171, 101, 133, 187, 67, 204, 239, 188, 155, 91, 78, 107, 222,
        243, 78, 235, 169, 190, 113, 78, 78, 105, 253, 62, 74, 25, 45, 183, 20, 223,
        216, 45, 140, 54, 251, 157, 191, 134, 58, 226, 239, 173, 196, 209, 127, 187,
        185, 142, 25, 242, 141, 249, 239, 151, 123, 8, 35, 189, 94, 238, 251, 61, 221,
        90, 82, 184, 121, 134, 118, 122, 45, 167, 255, 127, 199, 25, 183, 173, 23, 122,
        94, 247, 221, 82, 218, 186, 161, 143, 156, 110, 223, 43, 191, 255, 111, 13, 229,
        151, 52, 114, 139, 231, 252, 159, 199, 233, 249, 142, 146, 107, 42, 225, 246,
        81, 71, 90, 233, 222, 113, 119, 90, 165, 143, 243, 102, 251, 171, 207, 54, 103,
        123, 57, 158, 188, 238, 143, 45, 183, 18, 70, 136, 101, 159, 208, 111, 8, 107,
        196, 122, 114, 159, 185, 238, 222, 111, 2, 1, 130, 92, 36, 1, 129, 79, 20, 1,
        132, 125, 95, 129, 111,
    ];
    const EMB_DJW_GAP: &[u8] = &[
        214, 195, 196, 0, 1, 1, 4, 111, 130, 0, 1, 36, 37, 28, 195, 54, 51, 239, 81, 80,
        36, 17, 0, 0, 16, 144, 27, 224, 219, 45, 21, 203, 159, 75, 28, 30, 65, 221, 151,
        118, 132, 7, 199, 63, 81, 188, 36, 145, 17, 207, 228, 84, 197, 0, 17, 21, 172,
        9, 20, 20, 172, 163, 169, 9, 20, 169, 21, 7, 21, 20, 169, 22, 20, 21, 163, 7,
        247, 36, 6, 247, 247, 20, 169, 163, 36, 166, 37, 37, 4, 0, 56, 1, 0, 30, 7, 43,
        5, 9, 4, 3, 60, 87, 44, 56, 71, 18, 54, 108, 40, 3, 75, 23, 6, 47, 110, 17, 77,
        5, 21, 5, 130, 0, 0, 14, 130, 0, 0, 0, 3, 1, 85, 75, 135, 184, 19, 130, 0, 0, 4,
        127, 130, 0, 1, 35, 46, 36, 102, 100, 66, 126, 95, 80, 36, 6, 0, 0, 0, 96, 193,
        89, 169, 32, 68, 143, 158, 95, 126, 236, 148, 109, 133, 108, 234, 222, 146, 254,
        112, 154, 125, 221, 114, 236, 51, 35, 79, 6, 21, 10, 20, 7, 20, 13, 21, 9, 20,
        13, 22, 173, 164, 21, 20, 22, 8, 20, 166, 171, 247, 21, 36, 6, 20, 20, 166, 37,
        164, 248, 248, 248, 248, 20, 36, 36, 21, 20, 36, 179, 8, 36, 37, 20, 5, 3, 18,
        7, 30, 34, 45, 31, 56, 63, 48, 51, 38, 13, 89, 14, 116, 13, 36, 28, 43, 3, 1,
        36, 8, 45, 67, 124, 64, 78, 82, 106, 46, 60, 3, 21, 77,
    ];
    const EMB_TWO_DJW: &[u8] = &[
        214, 195, 196, 0, 1, 1, 4, 130, 8, 135, 104, 3, 20, 120, 114, 140, 9, 254, 238,
        56, 8, 36, 6, 0, 0, 0, 0, 0, 22, 220, 82, 5, 125, 235, 53, 171, 175, 56, 11,
        129, 23, 96, 34, 18, 81, 1, 208, 250, 239, 150, 140, 153, 97, 114, 134, 163, 86,
        216, 142, 139, 123, 23, 167, 181, 161, 78, 8, 37, 104, 105, 177, 36, 2, 19, 240,
        147, 17, 249, 63, 35, 31, 82, 42, 215, 181, 164, 117, 65, 42, 105, 249, 22, 243,
        156, 77, 142, 168, 50, 117, 197, 22, 168, 238, 52, 93, 180, 239, 116, 54, 200,
        57, 224, 36, 8, 151, 19, 236, 246, 166, 153, 89, 155, 235, 32, 19, 12, 36, 44,
        212, 64, 119, 199, 22, 1, 118, 185, 128, 53, 51, 30, 245, 201, 214, 76, 65, 144,
        91, 119, 4, 12, 214, 239, 10, 127, 105, 135, 140, 159, 1, 2, 14, 21, 1, 5, 38,
        33, 8, 54, 21, 83, 47, 92, 106, 116, 106, 118, 79, 29, 121, 14, 11, 124, 55, 16,
        14, 5, 57, 21, 26, 78, 14, 53, 3, 39, 12, 101, 36, 21, 51, 38, 15, 13, 17, 63,
        94, 30, 11, 3, 45, 129, 6, 84, 13, 43, 58, 14, 116, 23, 55, 129, 44, 80, 4, 72,
        126, 5, 50, 79, 11, 19, 110, 73, 7, 60, 6, 37, 111, 74, 46, 70, 130, 37, 114,
        50, 64, 83, 41, 88, 130, 30, 130, 39, 50, 33, 16, 7, 5, 24, 65, 13, 131, 2, 40,
        5, 16, 129, 72, 23, 8, 79, 44, 59, 51,
    ];
    const EMB_LZMA_GAP: &[u8] = &[
        214, 195, 196, 0, 1, 2, 4, 129, 102, 130, 0, 7, 115, 59, 46, 195, 54, 51, 239,
        122, 253, 55, 122, 88, 90, 0, 0, 0, 255, 18, 217, 65, 2, 0, 33, 1, 12, 0, 0, 0,
        143, 152, 65, 156, 224, 0, 121, 0, 83, 93, 0, 33, 16, 196, 116, 88, 37, 248,
        155, 96, 240, 208, 196, 139, 211, 157, 241, 132, 40, 31, 91, 77, 65, 24, 108,
        229, 209, 186, 53, 142, 218, 56, 11, 86, 76, 239, 186, 159, 223, 246, 64, 219,
        153, 168, 95, 60, 249, 123, 54, 94, 167, 72, 136, 6, 83, 27, 170, 230, 113, 114,
        96, 62, 108, 43, 3, 133, 93, 224, 1, 184, 183, 41, 111, 136, 163, 159, 106, 128,
        33, 144, 104, 168, 37, 0, 31, 253, 55, 122, 88, 90, 0, 0, 0, 255, 18, 217, 65,
        2, 0, 33, 1, 12, 0, 0, 0, 143, 152, 65, 156, 1, 0, 30, 17, 21, 172, 9, 20, 20,
        172, 1, 22, 20, 174, 7, 21, 20, 173, 9, 20, 20, 14, 36, 14, 36, 9, 36, 178, 7,
        37, 37, 4, 0, 56, 18, 253, 55, 122, 88, 90, 0, 0, 0, 255, 18, 217, 65, 2, 0, 33,
        1, 12, 0, 0, 0, 143, 152, 65, 156, 1, 0, 17, 1, 0, 30, 7, 43, 63, 59, 87, 44,
        90, 114, 124, 3, 10, 16, 17, 5, 21, 5, 130, 0, 0, 14, 130, 0, 0, 0, 3, 1, 85,
        75, 135, 184, 19, 130, 0, 0, 4, 129, 36, 130, 0, 7, 93, 39, 22, 102, 100, 66,
        126, 129, 49, 128, 0, 176, 0, 85, 0, 32, 244, 118, 98, 47, 135, 63, 49, 69, 40,
        79, 198, 53, 128, 82, 202, 88, 220, 250, 139, 124, 159, 222, 156, 74, 254, 183,
        183, 8, 134, 212, 144, 22, 98, 113, 156, 223, 194, 199, 189, 180, 226, 145, 158,
        221, 200, 183, 230, 219, 225, 4, 189, 118, 20, 69, 81, 162, 118, 228, 80, 18,
        88, 13, 191, 5, 138, 163, 0, 208, 139, 42, 28, 98, 179, 82, 0, 234, 237, 34,
        205, 164, 62, 29, 18, 99, 35, 2, 0, 34, 6, 21, 10, 20, 7, 20, 13, 21, 9, 20, 13,
        22, 172, 169, 164, 1, 31, 20, 11, 36, 1, 19, 37, 10, 248, 37, 1, 18, 36, 6, 36,
        16, 36, 184, 6, 18, 2, 0, 17, 3, 18, 7, 30, 34, 45, 75, 57, 64, 91, 13, 3, 14,
        9, 14, 8, 3, 1,
    ];
    const EMB_TWO_LZMA: &[u8] = &[
        214, 195, 196, 0, 1, 2, 4, 131, 36, 135, 104, 7, 65, 129, 68, 129, 19, 140, 9,
        254, 238, 86, 253, 55, 122, 88, 90, 0, 0, 0, 255, 18, 217, 65, 2, 0, 33, 1, 12,
        0, 0, 0, 143, 152, 65, 156, 224, 0, 85, 0, 33, 93, 0, 32, 232, 12, 160, 7, 140,
        230, 168, 192, 0, 140, 106, 157, 157, 204, 253, 35, 178, 216, 135, 2, 202, 128,
        57, 167, 147, 144, 53, 158, 171, 90, 126, 151, 129, 44, 253, 55, 122, 88, 90, 0,
        0, 0, 255, 18, 217, 65, 2, 0, 33, 1, 12, 0, 0, 0, 143, 152, 65, 156, 224, 0,
        171, 0, 163, 93, 0, 86, 127, 253, 86, 165, 115, 87, 156, 25, 44, 53, 14, 119,
        221, 191, 26, 187, 85, 251, 47, 54, 50, 217, 127, 5, 121, 92, 177, 172, 168, 37,
        70, 193, 36, 105, 121, 44, 139, 153, 19, 135, 215, 154, 221, 8, 64, 155, 164,
        33, 223, 170, 37, 241, 38, 156, 55, 71, 2, 114, 125, 208, 107, 54, 102, 245,
        162, 247, 153, 162, 254, 191, 145, 243, 212, 131, 62, 95, 237, 36, 100, 152, 40,
        250, 204, 28, 133, 81, 4, 127, 216, 207, 215, 239, 14, 13, 179, 11, 142, 232, 2,
        227, 130, 193, 126, 166, 140, 11, 241, 197, 24, 68, 112, 35, 198, 164, 252, 76,
        188, 51, 6, 25, 57, 49, 91, 118, 218, 61, 132, 148, 87, 178, 35, 93, 208, 127,
        188, 178, 194, 172, 210, 84, 26, 172, 192, 106, 212, 11, 226, 76, 18, 87, 143,
        233, 27, 21, 113, 4, 71, 252, 85, 201, 254, 22, 119, 253, 55, 122, 88, 90, 0, 0,
        0, 255, 18, 217, 65, 2, 0, 33, 1, 12, 0, 0, 0, 143, 152, 65, 156, 1, 0, 118, 2,
        6, 21, 32, 5, 38, 33, 54, 65, 64, 80, 57, 67, 114, 117, 125, 2, 80, 53, 12, 127,
        29, 8, 27, 34, 20, 20, 27, 57, 40, 21, 26, 24, 17, 14, 23, 3, 4, 8, 129, 22, 2,
        11, 11, 0, 14, 17, 15, 13, 10, 18, 22, 34, 3, 10, 11, 26, 11, 30, 85, 13, 10, 4,
        17, 116, 23, 15, 20, 25, 4, 6, 46, 15, 8, 79, 78, 8, 33, 7, 4, 7, 9, 19, 6, 11,
        51, 71, 10, 46, 26, 13, 23, 14, 57, 41, 23, 34, 19, 3, 9, 13, 7, 5, 24, 9, 99,
        12, 2, 6, 5, 16, 13, 8, 29, 5, 129, 17, 28, 31,
    ];
    const EMB_FGK: &[u8] = &[
        214, 195, 196, 0, 1, 16, 5, 96, 0, 130, 52, 132, 64, 1, 129, 117, 36, 16, 130,
        26, 36, 137, 131, 53, 130, 196, 16, 61, 2, 35, 20, 130, 34, 16, 233, 133, 8, 56,
        158, 148, 108, 116, 184, 86, 186, 81, 126, 172, 232, 101, 78, 141, 11, 203, 238,
        110, 87, 47, 55, 150, 154, 218, 249, 151, 232, 76, 103, 170, 1, 161, 114, 193,
        255, 218, 125, 120, 221, 251, 88, 201, 163, 215, 206, 245, 140, 95, 44, 57, 167,
        139, 182, 61, 102, 177, 218, 249, 211, 200, 59, 238, 240, 196, 56, 220, 54, 227,
        208, 191, 108, 146, 23, 74, 136, 239, 91, 54, 56, 139, 28, 66, 63, 232, 5, 58,
        168, 178, 29, 71, 35, 61, 21, 157, 5, 93, 99, 58, 103, 116, 204, 175, 155, 227,
        58, 123, 63, 123, 123, 255, 253, 197, 153, 138, 78, 203, 142, 227, 125, 109,
        189, 223, 93, 238, 107, 250, 190, 144, 232, 90, 45, 102, 173, 188, 147, 221,
        182, 108, 138, 199, 175, 21, 144, 44, 172, 151, 210, 10, 21, 85, 45, 110, 148,
        125, 159, 7, 23, 91, 110, 97, 56, 195, 180, 49, 18, 199, 184, 106, 148, 48, 159,
        39, 146, 211, 114, 124, 127, 221, 78, 55, 184, 215, 71, 62, 182, 50, 63, 21, 91,
        215, 107, 232, 39, 94, 193, 251, 18, 177, 125, 23, 226, 207, 145, 144, 72, 73,
        93, 24, 146, 122, 41, 12, 131, 89, 60, 34, 104, 24, 142, 76, 68, 154, 212, 38,
        26, 106, 12, 211, 0, 19, 32, 1, 129, 31, 36, 6, 36, 1, 18, 36, 1, 28, 20, 12,
        36, 19, 31, 1, 70, 36, 1, 64, 36, 7, 36, 1, 27, 36, 1, 37, 36, 181, 10, 19, 32,
        0, 51, 13, 129, 7, 129, 14, 31, 33, 55, 35, 66, 70, 125, 82, 64,
    ];
        let r = xorshift32(0x55aa_1234, 1600);
        let src: Vec<u8> = r[..256].iter().map(|&v| v as u8).collect();
        let mut tgt = Vec::with_capacity(1200);
        tgt.extend(r[256..856].iter().map(|&v| 0x20 + (v as u8 & 15)));
        tgt.extend(r[856..1456].iter().map(|&v| 0x90 + (v as u8 & 15)));
        assert_eq!(apply_vcdiff(&src, EMB_DJW_MG).unwrap(), tgt);
        assert_eq!(apply_vcdiff(&src, EMB_DJW_1G).unwrap(), tgt);

        let r2 = xorshift32(0x9e37_79b9, 1024);
        let gap_src: Vec<u8> = r2[..512].iter().map(|&v| v as u8).collect();
        let mut gap_tgt = Vec::with_capacity(768);
        gap_tgt.extend(r2[..200].iter().map(|&v| 0x41 + (v as u8 & 3)));
        gap_tgt.extend(std::iter::repeat_n(0u8, 56));
        gap_tgt.extend_from_slice(&gap_src[..256]);
        gap_tgt.extend(r2[512..768].iter().map(|&v| 0x41 + (v as u8 & 3)));
        assert_eq!(apply_vcdiff(&gap_src, EMB_DJW_GAP).unwrap(), gap_tgt);
        assert_eq!(apply_vcdiff(&gap_src, EMB_LZMA_GAP).unwrap(), gap_tgt);

        let two_tgt: Vec<u8> = xorshift32(777, 1000)
            .into_iter()
            .map(|v| if v & 3 != 0 { b'A' } else { b'B' })
            .collect();
        assert_eq!(apply_vcdiff(&[], EMB_TWO_DJW).unwrap(), two_tgt);
        assert_eq!(apply_vcdiff(&[], EMB_TWO_LZMA).unwrap(), two_tgt);

        let fgk_err = apply_vcdiff(&src, EMB_FGK).unwrap_err().to_string();
        assert!(fgk_err.contains("16 (FGK)"), "{fgk_err}");

        for (label, patch, adler_pos, boundaries) in [
            ("djw", EMB_DJW_GAP, 14usize, [(119usize, 256usize), (138, 512)]),
            ("lzma", EMB_LZMA_GAP, 15usize, [(239usize, 256usize), (258, 512)]),
        ] {
            for end in 0..patch.len() {
                if let Some((_, out_len)) = boundaries.into_iter().find(|&(b, _)| b == end) {
                    assert_eq!(
                        apply_vcdiff(&gap_src, &patch[..end]).unwrap(),
                        gap_tgt[..out_len],
                        "{label} window boundary {end}"
                    );
                } else {
                    assert!(
                        apply_vcdiff(&gap_src, &patch[..end]).is_err(),
                        "{label} prefix {end}"
                    );
                }
            }
            let mut bad_adler = patch.to_vec();
            bad_adler[adler_pos] ^= 0x80;
            assert!(
                apply_vcdiff(&gap_src, &bad_adler)
                    .unwrap_err()
                    .to_string()
                    .contains("Adler"),
                "{label} adler"
            );
        }

        // Trailing unused byte in a compressed DJW section must be rejected.
        let mut djw_sec = EMB_DJW_GAP[18..54].to_vec();
        djw_sec.push(0);
        let mut djw_trailing = vec![0xd6, 0xc3, 0xc4, 0, 1, 1];
        djw_trailing.extend(comp_window(256, 1, &djw_sec, &EMB_DJW_GAP[54..91], &EMB_DJW_GAP[91..119]));
        assert!(apply_vcdiff(&gap_src, &djw_trailing).is_err());

        // Trailing unused byte, 1-byte under-declared dec_size (121 vs 122), over-declared
        // dec_size (123 vs 122), and truncated compressed payload must all be rejected.
        let lz_orig = &EMB_LZMA_GAP[19..134];
        assert_eq!(lz_orig[0], 122);
        let lz_wrap = |sec: &[u8]| {
            let mut p = vec![0xd6, 0xc3, 0xc4, 0, 1, 2];
            p.extend(comp_window(256, 7, sec, &EMB_LZMA_GAP[134..193], &EMB_LZMA_GAP[193..239]));
            p
        };
        let mut lz_trailing = lz_orig.to_vec();
        lz_trailing.push(0);
        assert!(apply_vcdiff(&gap_src, &lz_wrap(&lz_trailing)).is_err());
        // Isolate chunk-boundary validation with an ADD-only 121-byte window (no inst short-read).
        let mut lz_isolated_ok = vec![0xd6, 0xc3, 0xc4, 0, 1, 2];
        lz_isolated_ok.extend(comp_window(122, 1, lz_orig, &[1, 122], &[]));
        assert_eq!(apply_vcdiff(&[], &lz_isolated_ok).unwrap().len(), 122);
        let mut lz_short_decl = lz_orig.to_vec();
        lz_short_decl[0] = 121;
        let mut lz_isolated_short = vec![0xd6, 0xc3, 0xc4, 0, 1, 2];
        lz_isolated_short.extend(comp_window(121, 1, &lz_short_decl, &[1, 121], &[]));
        assert!(apply_vcdiff(&[], &lz_isolated_short).is_err());
        assert!(apply_vcdiff(&gap_src, &lz_wrap(&lz_short_decl)).is_err());
        let mut lz_long_decl = lz_orig.to_vec();
        lz_long_decl[0] = 123;
        assert!(apply_vcdiff(&gap_src, &lz_wrap(&lz_long_decl)).is_err());
        assert!(apply_vcdiff(&gap_src, &lz_wrap(&lz_orig[..lz_orig.len() - 1])).is_err());
        assert!(apply_vcdiff(&gap_src, &lz_wrap(&lz_orig[..25])).is_err());
    }

    #[test]
    fn rejects_malformed_djw_and_lzma_sections() {
        for id in [1u8, 2] {
            let wrap = |size: usize, data: &[u8]| {
                let mut p = vec![0xd6, 0xc3, 0xc4, 0, 1, id];
                p.extend(comp_window(size, 1, data, &[1, 1], &[]));
                p
            };
            // dec_size == 0, dec_size > target window, and huge dec_size bomb on tiny payload.
            assert!(apply_vcdiff(&[], &wrap(1, &[0])).is_err());
            assert!(apply_vcdiff(&[], &wrap(4, &[5, 0, 0])).is_err());
            let mut bomb = Vec::new();
            integer(&mut bomb, 200 * 1024 * 1024);
            bomb.extend([0, 0, 0, 0]);
            assert!(apply_vcdiff(&[], &wrap(200 * 1024 * 1024, &bomb)).is_err());
        }

        // DJW structural errors: empty code-length table, oversubscribed table, RUN_0 shift overflow.
        let djw = |size: usize, payload: &[u8]| {
            let mut sec = Vec::new();
            integer(&mut sec, size);
            sec.extend_from_slice(payload);
            let mut p = vec![0xd6, 0xc3, 0xc4, 0, 1, 1];
            p.extend(comp_window(size, 1, &sec, &[2], &[]));
            p
        };
        assert!(apply_vcdiff(&[], &djw(1, &[0; 8])).is_err());
        // groups=1 (000), extra=0 (0000), first three 4-bit lengths = 1,1,1 (oversubscribed).
        assert!(apply_vcdiff(&[], &djw(1, &[0x00, 0x04, 0x44, 0x00, 0x00, 0x00])).is_err());
        // groups=1 (000), extra=0 (0000), cl_clen[0]=1 (0001), rest 0 -> 1-symbol RUN_0, then zeros.
        let mut run_overflow = vec![0u8; 64];
        run_overflow[1] = 0x04;
        assert!(apply_vcdiff(&[], &djw(1, &run_overflow)).is_err());

        // LZMA / XZ header validation.
        let stream_hdr = |flags: [u8; 2]| {
            let mut h = b"\xfd7zXZ\0".to_vec();
            h.extend(with_xz_crc(flags.to_vec()));
            h
        };
        let block_hdr = |body: &[u8]| {
            assert_eq!((body.len() + 5) % 4, 0);
            let mut raw = vec![((body.len() + 5) / 4 - 1) as u8];
            raw.extend_from_slice(body);
            with_xz_crc(raw)
        };
        let lz = |xz: &[u8], dec_size: usize| {
            let mut sec = Vec::new();
            integer(&mut sec, dec_size);
            sec.extend_from_slice(xz);
            let mut inst = vec![1];
            integer(&mut inst, dec_size);
            let mut p = vec![0xd6, 0xc3, 0xc4, 0, 1, 2];
            p.extend(comp_window(dec_size, 1, &sec, &inst, &[]));
            p
        };
        // Sanity check: valid 4 KiB dict XZ header + 2-byte uncompressed LZMA2 chunk "hi".
        let mut valid_xz = stream_hdr([0, 0]);
        valid_xz.extend(block_hdr(&[0x00, 0x21, 0x01, 0x00, 0x00, 0x00, 0x00]));
        valid_xz.extend([0x01, 0x00, 0x01, b'h', b'i']);
        assert_eq!(apply_vcdiff(&[], &lz(&valid_xz, 2)).unwrap(), b"hi");

        // Multi-window uncompressed chunk reuse (0x02 preserves dictionary).
        let mut w2 = vec![0xd6, 0xc3, 0xc4, 0, 1, 2];
        let mut s1 = vec![2];
        s1.extend_from_slice(&valid_xz);
        let mut s2 = vec![2, 0x02, 0x00, 0x01, b'!', b'?'];
        w2.extend(comp_window(2, 1, &s1, &[3], &[]));
        w2.extend(comp_window(2, 1, &s2, &[3], &[]));
        assert_eq!(apply_vcdiff(&[], &w2).unwrap(), b"hi!?");
        s2.push(0);
        let mut w2_extra = vec![0xd6, 0xc3, 0xc4, 0, 1, 2];
        w2_extra.extend(comp_window(2, 1, &s1, &[3], &[]));
        w2_extra.extend(comp_window(2, 1, &s2, &[3], &[]));
        assert!(apply_vcdiff(&[], &w2_extra).is_err());

        // Excess chunk output (3 bytes vs dec_size 2) must not spill into window 2.
        let mut spill_xz = stream_hdr([0, 0]);
        spill_xz.extend(block_hdr(&[0x00, 0x21, 0x01, 0x00, 0x00, 0x00, 0x00]));
        spill_xz.extend([0x01, 0x00, 0x02, b'h', b'i', b'!']);
        let mut spill_s1 = vec![2];
        spill_s1.extend_from_slice(&spill_xz);
        let mut spill_patch = vec![0xd6, 0xc3, 0xc4, 0, 1, 2];
        spill_patch.extend(comp_window(2, 1, &spill_s1, &[3], &[]));
        spill_patch.extend(comp_window(1, 1, &[1], &[2], &[]));
        assert!(apply_vcdiff(&[], &spill_patch).is_err());

        // Trailing LZMA2 end-of-stream marker (0x00) is rejected.
        let mut with_eos = valid_xz.clone();
        with_eos.push(0x00);
        assert!(apply_vcdiff(&[], &lz(&with_eos, 2)).is_err());

        // Valid 100 KiB decoded section crossing the 64 KiB read-chunk boundary.
        let expected_100k: Vec<u8> = (0..102_400usize).map(|i| (i * 13) as u8).collect();
        let mut xz_100k = stream_hdr([0, 0]);
        xz_100k.extend(block_hdr(&[0x00, 0x21, 0x01, 0x00, 0x00, 0x00, 0x00]));
        xz_100k.extend([0x01, 0xff, 0xff]); // 65,536 bytes (reset dict)
        xz_100k.extend_from_slice(&expected_100k[..65_536]);
        let rem = 102_400 - 65_536;
        xz_100k.push(0x02); // preserve dict
        xz_100k.extend_from_slice(&((rem - 1) as u16).to_be_bytes());
        xz_100k.extend_from_slice(&expected_100k[65_536..]);
        assert_eq!(apply_vcdiff(&[], &lz(&xz_100k, 102_400)).unwrap(), expected_100k);

        // Unframed custom code table inheriting the outer LZMA compressor, with a 3,072-byte
        // instruction section (exceeding the 1,536-byte custom table target size).
        let mut long_inst = Vec::with_capacity(3072);
        for _ in 0..1536 {
            long_inst.extend([1, 1]); // ADD with explicit size 1
        }
        let mut inst_sec = Vec::new();
        integer(&mut inst_sec, long_inst.len());
        inst_sec.extend(stream_hdr([0, 0]));
        inst_sec.extend(block_hdr(&[0x00, 0x21, 0x01, 0x00, 0x00, 0x00, 0x00]));
        inst_sec.push(0x01);
        inst_sec.extend_from_slice(&((long_inst.len() - 1) as u16).to_be_bytes());
        inst_sec.extend_from_slice(&long_inst);
        let mut noop_table = vec![0u8; 1536];
        noop_table[0] = 1; // opcode 0: ADD (size from inst stream)
        let mut custom = vec![4, 3];
        custom.extend(comp_window(1536, 2, &noop_table, &inst_sec, &[]));
        let mut ct_patch = vec![0xd6, 0xc3, 0xc4, 0, 3, 2]; // VCD_DECOMPRESS | VCD_CODETABLE, LZMA
        integer(&mut ct_patch, custom.len());
        ct_patch.extend(custom);
        ct_patch.extend(window(&[0], 3, b"xyz", &[0, 3], &[]));
        assert_eq!(apply_vcdiff(&[], &ct_patch).unwrap(), b"xyz");

        // Bad magic, stream flags, stream CRC, index-sized block, block CRC, reserved flags,
        // optional block sizes (zero/nonzero), 2 filters, wrong filter ID, wrong props len,
        // oversized dicts (props 30/32/40/41), bad pad.
        let mut bad_magic = valid_xz.clone();
        bad_magic[0] ^= 1;
        let mut bad_scrc = valid_xz.clone();
        bad_scrc[11] ^= 1;
        let mut bad_bcrc = valid_xz.clone();
        bad_bcrc[23] ^= 1;
        let make_blk = |b: &[u8]| [stream_hdr([0, 0]), block_hdr(b), vec![0x01, 0, 1, b'h', b'i']].concat();
        for bad in [
            bad_magic,
            bad_scrc,
            bad_bcrc,
            [stream_hdr([0, 1]), block_hdr(&[0, 0x21, 1, 0, 0, 0, 0]), vec![1, 0, 1, b'h', b'i']].concat(),
            [stream_hdr([1, 0]), block_hdr(&[0, 0x21, 1, 0, 0, 0, 0]), vec![1, 0, 1, b'h', b'i']].concat(),
            [stream_hdr([0, 0]), vec![0x00, 0, 0, 0]].concat(),
            make_blk(&[0x04, 0x21, 1, 0, 0, 0, 0]),
            make_blk(&[0x40, 0x00, 0x21, 1, 0, 0, 0]),
            make_blk(&[0x40, 0x05, 0x21, 1, 0, 0, 0]),
            make_blk(&[0x80, 0x02, 0x21, 1, 0, 0, 0]),
            make_blk(&[0xc0, 0x05, 0x02, 0x21, 1, 0, 0]),
            make_blk(&[0x01, 0x21, 1, 0, 0x21, 1, 0]),
            make_blk(&[0x00, 0x20, 1, 0, 0, 0, 0]),
            make_blk(&[0x00, 0x21, 2, 0, 0, 0, 0]),
            make_blk(&[0x00, 0x21, 1, 30, 0, 0, 0]),
            make_blk(&[0x00, 0x21, 1, 32, 0, 0, 0]),
            make_blk(&[0x00, 0x21, 1, 40, 0, 0, 0]),
            make_blk(&[0x00, 0x21, 1, 41, 0, 0, 0]),
            make_blk(&[0x00, 0x21, 1, 0, 0, 0, 1]),
        ] {
            assert!(apply_vcdiff(&[], &lz(&bad, 2)).is_err());
        }
    }


    #[test]
    fn rejects_bad_headers_lengths_flags_addresses_and_surplus_bytes() {
        let valid = [HEADER, &window(&[0], 1, b"x", &[2], &[])].concat();
        for (at, value) in [
            (0, 0),
            (3, 1),
            (4, 8),
            (5, 3),
            (5, 8),
            (6, 6),
            (6, 8),
            (7, 2),
            (8, 1),
            (8, 8),
            (9, 0),
            (10, 2),
            (11, 1),
            (13, 3),
        ] {
            let mut bad = valid.clone();
            bad[at] = value;
            assert!(apply_vcdiff(&[], &bad).is_err(), "byte {at}");
        }
        let mut surplus = valid.clone();
        surplus[6] += 1;
        surplus.push(0);
        assert!(apply_vcdiff(&[], &surplus).is_err());
        for bad in [
            vec![0, 128, 0],
            vec![0, 0xff],
            vec![0xff; 24],
            window(&[0], 268_435_457, b"x", &[0, 1], &[]),
            window(&[1, 2, 0], 1, &[], &[19, 1], &[0]),
            window(&[2, 1, 0], 1, &[], &[19, 1], &[0]),
            window(&[1, 1, 0], 4, &[], &[20], &[0]),
            window(&[0], 1, &[], &[19, 1], &[0]),
            window(&[0], 1, &[], &[35, 1], &[1]),
            window(&[0], 1, b"xy", &[2], &[]),
            window(&[0], 1, b"x", &[2], &[1]),
            window(&[0], 1, b"x", &[2, 1], &[]),
            window(&[0], 1, b"x", &[1, 128, 1], &[]),
            window(&[0], 1, b"x", &[&[1][..], &[255; 20], &[0]].concat(), &[]),
        ] {
            assert!(apply_vcdiff(b"a", &[HEADER, &bad].concat()).is_err());
        }
        for tail in [&[2, 2, 0, 0][..], &[2, 3, 255, 1, 0], &[4, 127], &[1]] {
            assert!(apply_vcdiff(&[], &[&HEADER[..4], tail].concat()).is_err());
        }
    }

    #[test]
    fn sidecars_are_case_insensitive_and_ordered_by_format_then_alias() {
        let dir = TempDirGuard::new("vcdiff-discovery");
        let path = dir.join("Game.v1.nes");
        let auto = || try_auto_patch(b"A", path.to_str().unwrap()).unwrap();
        fs::write(dir.join("Game.ips"), b"unrelated").unwrap();
        assert_eq!(auto(), b"A");
        let names = ["IPS", "Ups", "BPS", "XDELTA", "xDelta3", "VCDIFF"];
        for (i, ext) in names.iter().enumerate().rev() {
            let value = b'B' + i as u8;
            let patch = match i {
                0 => b"PATCH\0\0\0\0\x01BEOF".to_vec(),
                1 => {
                    let mut ups = b"UPS1\x81\x81\x80".to_vec();
                    ups.extend([b'A' ^ value, 0]);
                    ups.extend([0; 12]);
                    ups
                }
                2 => {
                    let mut bps = b"BPS1".to_vec();
                    for n in [1, 1, 0, 1] {
                        write_varint(&mut bps, n);
                    }
                    bps.push(value);
                    bps.extend([0; 12]);
                    bps
                }
                _ => [HEADER, &window(&[0], 1, &[value], &[2], &[])].concat(),
            };
            fs::write(dir.join(&format!("game.v1.{ext}")), patch).unwrap();
            assert_eq!(auto(), [value]);
        }
        let expected = names.map(|ext| dir.join(&format!("game.v1.{ext}")));
        assert_eq!(find_auto_patches(&path).unwrap(), expected);
    }
}
