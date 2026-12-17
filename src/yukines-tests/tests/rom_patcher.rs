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
            for bit in [1, 2, 4] {
                patch[9] = bit;
                let error = apply_vcdiff(&[], &patch).unwrap_err().to_string();
                assert!(error.contains("secondary compressor") && error.contains(&id.to_string()));
            }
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
