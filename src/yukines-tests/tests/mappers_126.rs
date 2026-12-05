#![allow(non_snake_case)]
//! Mapper 126 legacy-dump CHR fix (CRC over PRG+CHR, A18 block swaps).
//!
//! Unit and regression test suite.

use yukines_core::mappers::m100_199::mapper126::{apply_old_dump_chr_fix, compute_rom_crc};

#[test]
fn compute_rom_crc_continues_across_prg_and_chr() {
    let prg = b"1234";
    let chr = b"56789";

    assert_eq!(0xCBF4_3926u32, compute_rom_crc(prg, chr));
}

fn bank_pattern() -> Vec<u8> {
    let mut chr = vec![0u8; 0x100000];
    for bank in 0..4usize {
        for i in 0..0x40000 {
            chr[bank * 0x40000 + i] = bank as u8;
        }
    }
    chr
}

fn known_old_dump_crc_swaps_chr_a18_blocks(crc: u32) {
    let mut chr = bank_pattern();

    assert!(apply_old_dump_chr_fix(&mut chr, crc));

    assert_eq!(1, chr[0x00000]);
    assert_eq!(0, chr[0x40000]);
    assert_eq!(3, chr[0x80000]);
    assert_eq!(2, chr[0xC0000]);
}

#[test]
fn known_old_dump_crc_swaps_chr_a18_blocks__crc_1875624713() {
    known_old_dump_crc_swaps_chr_a18_blocks(0xEAD8_0031);
}

#[test]
fn known_old_dump_crc_swaps_chr_a18_blocks__crc_3940024369() {
    known_old_dump_crc_swaps_chr_a18_blocks(0x6FCB_C309);
}

#[test]
fn unrecognized_crc_does_not_modify_chr() {
    let mut chr = bank_pattern();

    assert!(!apply_old_dump_chr_fix(&mut chr, 0x1234_5678));

    assert_eq!(0, chr[0x00000]);
    assert_eq!(1, chr[0x40000]);
    assert_eq!(2, chr[0x80000]);
    assert_eq!(3, chr[0xC0000]);
}
