//! P0 infrastructure tests: machine timing constants, mixer channels,
//! save-state codec, cartridge data/battery format and nametable mirroring.
//!
//! These were originally `#[cfg(test)]` blocks inside `yukines-core`; the port
//! plan requires all tests to live in the separate `yukines-tests` crate and to
//! exercise the core through its public API only.

use yukines_core::audio::{calibration, AudioChannel};
use yukines_core::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use yukines_core::ppu::Mirroring;
use yukines_core::rom::cartridge::{CartData, Cartridge, DEFAULT_WRAM_LEN};
use yukines_core::rom::SAV_MAGIC;
use yukines_core::savestate::{
    StateReader, StateWriter, CURRENT_STATE_VERSION, MIN_STATE_VERSION, STATE_MAGIC,
};
use yukines_core::Machine;

struct Dummy;

impl Mapper for Dummy {
    fn cpu_read(&mut self, _cart: &CartData, _addr: u16, _ctx: &CpuBusCtx) -> u8 {
        0
    }
    fn peek_cpu(&self, _cart: &CartData, _addr: u16, _ctx: &CpuBusCtx) -> u8 {
        0
    }
    fn cpu_write(&mut self, _cart: &mut CartData, _addr: u16, _val: u8, _ctx: &CpuBusCtx) {}
    fn ppu_read(&mut self, _cart: &CartData, _addr: u16, _ctx: &PpuBusCtx) -> u8 {
        0
    }
    fn ppu_write(&mut self, _cart: &mut CartData, _addr: u16, _val: u8, _ctx: &PpuBusCtx) {}
}

fn cart_with_prg(n: usize) -> CartData {
    CartData {
        prg: vec![0u8; n],
        ..CartData::default()
    }
}

#[test]
fn machine_clock_constants_match_reference() {
    assert_eq!(Machine::Ntsc.cpu_rate(), 1_789_772.5);
    assert_eq!(Machine::Pal.cpu_rate(), 1_662_607.0);
    assert_eq!(Machine::Dendy.cpu_rate(), 1_773_447.5);
    assert_eq!(Machine::Ntsc.dots_per_cpu_cycle(), (3, 1));
    assert_eq!(Machine::Pal.dots_per_cpu_cycle(), (16, 5));
    assert_eq!(Machine::Dendy.dots_per_cpu_cycle(), (3, 1));
    assert_eq!(Machine::Ntsc.scanlines(), 262);
    assert_eq!(Machine::Pal.scanlines(), 312);
    assert_eq!(Machine::Dendy.scanlines(), 312);
    assert_eq!(Machine::default(), Machine::Ntsc);
}

#[test]
fn mixer_channel_indices_match_order() {
    assert_eq!(AudioChannel::Pulse1.index(), 0);
    assert_eq!(AudioChannel::StudyBox.index(), 11);
    assert_eq!(AudioChannel::Count.index(), 13);
    assert_eq!(AudioChannel::TaikeeAdpcm.index(), 12);
    assert_eq!(AudioChannel::COUNT, 13);
    assert_eq!(AudioChannel::ALL.len(), AudioChannel::COUNT);
    for (i, ch) in AudioChannel::ALL.iter().enumerate() {
        assert_eq!(ch.index(), i);
        assert_eq!(AudioChannel::from(i), *ch);
    }
    assert_eq!(AudioChannel::from(13), AudioChannel::Count);
}

#[test]
fn expansion_audio_calibration_matches_reference() {
    assert!((calibration::FDS_STEP - 0.008).abs() < 1e-7);
    assert!((calibration::PULSE_STEP - 0.2976319 / 15.0).abs() < 1e-9);
    assert!((calibration::MMC5_PCM_STEP - 0.009342428).abs() < 1e-12);
    assert!((calibration::N163_DEFAULT_STEP - 0.007936851).abs() < 1e-12);
    assert!((calibration::N163_SUBMAPPER3_STEP - 0.005266195).abs() < 1e-12);
    assert!((calibration::N163_SUBMAPPER4_STEP - 0.008_840_91).abs() < 1e-12);
    assert!((calibration::N163_SUBMAPPER5_STEP - 0.011455049).abs() < 1e-12);
    assert!((calibration::SUNSOFT5B_STEP - 0.002847325).abs() < 1e-12);
    assert!((calibration::VRC7_STEP - 0.000322188).abs() < 1e-12);
}

#[test]
fn state_magic_and_versions_match_reference() {
    assert_eq!(STATE_MAGIC, b"YUKISTAT");
    assert_eq!(MIN_STATE_VERSION, 5);
    assert_eq!(CURRENT_STATE_VERSION, 13);
    assert_eq!(SAV_MAGIC, 0x4E53_5631);
}

#[test]
fn state_scalars_roundtrip_as_little_endian() {
    let mut w = StateWriter::new();
    w.write_u8(0x12);
    w.write_i8(-2);
    w.write_bool(true);
    w.write_bool(false);
    w.write_u16(0xABCD);
    w.write_i16(-1234);
    w.write_u32(0xDEAD_BEEF);
    w.write_i32(-7);
    w.write_i64(0x0102_0304_0506_0708);
    w.write_f32(0.5);
    w.write_f64(-2.25);
    w.write_bytes(&[1, 2, 3]);
    w.write_sized_bytes(&[9, 8]);

    let bytes = w.into_bytes();
    assert_eq!(&bytes[0..1], &[0x12]);
    assert_eq!(&bytes[1..2], &[0xFE]);
    assert_eq!(&bytes[2..4], &[1, 0]);
    assert_eq!(&bytes[4..6], &[0xCD, 0xAB]);

    let mut r = StateReader::new(&bytes);
    assert_eq!(r.read_u8().unwrap(), 0x12);
    assert_eq!(r.read_i8().unwrap(), -2);
    assert!(r.read_bool().unwrap());
    assert!(!r.read_bool().unwrap());
    assert_eq!(r.read_u16().unwrap(), 0xABCD);
    assert_eq!(r.read_i16().unwrap(), -1234);
    assert_eq!(r.read_u32().unwrap(), 0xDEAD_BEEF);
    assert_eq!(r.read_i32().unwrap(), -7);
    assert_eq!(r.read_i64().unwrap(), 0x0102_0304_0506_0708);
    assert_eq!(r.read_f32().unwrap(), 0.5);
    assert_eq!(r.read_f64().unwrap(), -2.25);
    assert_eq!(r.read_bytes(3).unwrap(), &[1, 2, 3]);
    assert_eq!(r.read_sized_bytes().unwrap(), &[9, 8]);
    assert!(r.is_empty());
}

#[test]
fn state_bool_is_one_byte_and_nonzero_is_true() {
    let mut w = StateWriter::new();
    w.write_bool(true);
    w.write_bool(false);
    assert_eq!(w.len(), 2);
    assert_eq!(w.into_bytes(), vec![1, 0]);

    let mut r = StateReader::new(&[0x02, 0x00, 0xFF]);
    assert!(r.read_bool().unwrap());
    assert!(!r.read_bool().unwrap());
    assert!(r.read_bool().unwrap());
}

#[test]
fn state_sized_bytes_prefix_is_i32_length() {
    let mut w = StateWriter::new();
    w.write_sized_bytes(&[0xAA, 0xBB, 0xCC]);
    let bytes = w.into_bytes();
    assert_eq!(&bytes[0..4], &[3, 0, 0, 0]);
    assert_eq!(bytes.len(), 7);
}

#[test]
fn state_reads_past_end_fail_loudly() {
    let mut r = StateReader::new(&[1, 0]);
    assert!(r.read_u32().is_err());
    assert_eq!(r.position(), 0);
    assert_eq!(r.remaining(), 2);
    assert!(r.read_u16().is_ok());
    assert!(r.is_empty());
    assert!(r.read_u8().is_err());
}

#[test]
fn state_negative_sized_length_is_rejected() {
    let mut w = StateWriter::new();
    w.write_i32(-1);
    let bytes = w.into_bytes();
    let mut r = StateReader::new(&bytes);
    assert!(r.read_sized_bytes().is_err());
}

#[test]
fn cartridge_bank_counts_never_divide_by_zero() {
    let empty = CartData::default();
    assert_eq!(empty.prg_bank_count(16384), 1);
    assert_eq!(empty.chr_bank_count(8192), 1);
    assert_eq!(empty.prg_bank_mask16(), 0);
    assert_eq!(cart_with_prg(0x8000).prg_bank_count(16384), 2);
    assert_eq!(cart_with_prg(0x8000).prg_bank_mask16(), 1);
}

#[test]
fn cartridge_address_lines_match_wrapped_banks_and_short_chips() {
    for len in [512, 1024, 1536, 3072, 4096, 8192] {
        let mut cart = cart_with_prg(len);
        for (i, byte) in cart.prg.iter_mut().enumerate() {
            *byte = (i % 251) as u8;
        }
        cart.chr = cart.prg.clone();
        cart.chr_is_ram = true;
        for bank in [i32::MIN, -9, -1, 0, 1, 5, i32::MAX] {
            for offset in [0, 1, 511, 512, 1023, 1024, 0x1fff] {
                let page = bank.rem_euclid((len / 1024).max(1) as i32) as usize;
                let index = (page * 1024 + (offset & 1023)) % len;
                let expected = cart.prg[index];
                assert_eq!(cart.read_prg_bank(bank, 1024, offset), expected);
                assert_eq!(cart.read_chr_bank(bank, 1024, offset), expected);
                cart.write_chr_bank(bank, 1024, offset, !expected);
                assert_eq!(cart.chr[index], !expected);
                cart.chr[index] = expected;
            }
        }
    }
}

#[test]
fn cartridge_negative_banks_wrap_like_rem_euclid() {
    let mut cart = cart_with_prg(0x8000);
    cart.prg[0] = 0xAA;
    cart.prg[0x4000] = 0xBB;
    assert_eq!(cart.read_prg_bank(0, 16384, 0), 0xAA);
    assert_eq!(cart.read_prg_bank(1, 16384, 0), 0xBB);
    assert_eq!(cart.read_prg_bank(-1, 16384, 0), 0xBB);
    assert_eq!(cart.read_prg_bank(-2, 16384, 0), 0xAA);
}

#[test]
fn cartridge_bank_offsets_are_masked_within_the_bank() {
    let mut cart = cart_with_prg(0x4000);
    cart.prg[0x0123] = 0x5A;
    assert_eq!(cart.read_prg_bank(0, 16384, 0x0123), 0x5A);
    assert_eq!(cart.read_prg_bank(0, 16384, 0x0123 | 0x4000), 0x5A);
}

#[test]
fn cartridge_empty_prg_and_chr_reads_are_safe() {
    let cart = CartData::default();
    assert_eq!(cart.read_prg_bank(0, 8192, 0), 0);
    assert_eq!(cart.read_chr_bank(0, 1024, 0), 0);
}

#[test]
fn cartridge_chr_writes_only_touch_chr_ram() {
    let mut cart = CartData {
        chr: vec![0u8; 0x2000],
        ..CartData::default()
    };
    cart.write_chr_bank(0, 0x400, 1, 0x11);
    assert_eq!(cart.chr[1], 0);
    cart.chr_is_ram = true;
    cart.write_chr_bank(0, 0x400, 1, 0x22);
    assert_eq!(cart.chr[1], 0x22);
    cart.write_chr_bank(7, 0x400, 1, 0x33);
    assert_eq!(cart.chr[0x1C01], 0x33);
}

#[test]
fn cartridge_wram_resize_keeps_minimum_and_data() {
    let mut cart = CartData::default();
    cart.wram[0] = 0x42;
    cart.resize_wram_from_header(0x1000);
    assert_eq!(cart.wram.len(), DEFAULT_WRAM_LEN);
    assert_eq!(cart.wram[0], 0x42);
    cart.resize_wram_from_header(0x8000);
    assert_eq!(cart.wram.len(), 0x8000);
    assert_eq!(cart.wram[0], 0x42);
    assert_eq!(cart.wram[0x7FFF], 0);
}

#[test]
fn battery_blocks_roundtrip_with_magic() {
    let mut cart = cart_with_prg(0x4000);
    cart.wram[0] = 0x12;
    cart.wram[0x1234] = 0x34;
    let mut mapper = Dummy;
    let bytes = cart.battery_bytes(&mapper);
    assert_eq!(&bytes[0..4], &[0x31, 0x56, 0x53, 0x4E]);
    assert_eq!(&bytes[4..8], &[1, 0, 0, 0]);
    let mut restored = cart_with_prg(0x4000);
    restored.load_battery_bytes(&bytes, &mut mapper).unwrap();
    assert_eq!(restored.wram, cart.wram);
}

#[test]
fn raw_wram_battery_image_is_accepted() {
    let mut cart = cart_with_prg(0x4000);
    let mut mapper = Dummy;
    let raw = vec![0x77u8; DEFAULT_WRAM_LEN];
    cart.load_battery_bytes(&raw, &mut mapper).unwrap();
    assert!(cart.wram.iter().all(|b| *b == 0x77));
}

#[test]
fn cartridge_state_roundtrip_preserves_wram_and_chr() {
    let mut cart = cart_with_prg(0x8000);
    cart.chr = vec![0u8; 0x2000];
    cart.chr_is_ram = true;
    cart.wram[5] = 0x99;
    cart.chr[7] = 0xAB;
    let cart = Cartridge::new(cart, Box::new(Dummy));

    let mut w = StateWriter::new();
    cart.save_state(&mut w);
    let bytes = w.into_bytes();
    assert_eq!(bytes.len(), DEFAULT_WRAM_LEN + 0x2000);

    let mut restored = Cartridge::new(
        CartData {
            chr: vec![0u8; 0x2000],
            chr_is_ram: true,
            ..CartData::default()
        },
        Box::new(Dummy),
    );
    let mut r = StateReader::new(&bytes);
    restored.load_state(&mut r, 13).unwrap();
    assert!(r.is_empty());
    assert_eq!(restored.data.wram[5], 0x99);
    assert_eq!(restored.data.chr[7], 0xAB);
}

#[test]
fn mirroring_from_ines_flag() {
    assert_eq!(Mirroring::from_ines_flag(0x00), Mirroring::Horizontal);
    assert_eq!(Mirroring::from_ines_flag(0x01), Mirroring::Vertical);
    assert_eq!(Mirroring::from_ines_flag(0x08), Mirroring::FourScreen);
    assert_eq!(Mirroring::from_ines_flag(0x09), Mirroring::FourScreen);
    assert!(Mirroring::FourScreen.is_four_screen());
}
