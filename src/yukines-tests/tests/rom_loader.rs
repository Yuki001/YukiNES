//! ROM container loading (P1, T03): ZIP entry selection, iNES/NES 2.0 header
//! decoding and UNIF board resolution.

use std::io::Write;

use yukines_core::rom::loader::{parse_ines, read_rom_bytes};
use yukines_core::rom::unif;
use yukines_core::ppu::Mirroring;
use yukines_tests::{testrom_path, TempDirGuard};

/// Minimal valid NROM image: 2 x 16 KiB PRG, 8 KiB CHR.
fn nrom_image() -> Vec<u8> {
    let mut rom = vec![b'N', b'E', b'S', 0x1A, 2, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    rom.resize(16 + 2 * 16384 + 8192, 0);
    rom
}

fn ascii(s: &str) -> Vec<u8> {
    s.as_bytes().to_vec()
}

fn push_chunk(data: &mut Vec<u8>, id: &str, payload: &[u8]) {
    data.extend_from_slice(id.as_bytes());
    data.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    data.extend_from_slice(payload);
}

fn unif_header() -> Vec<u8> {
    let mut data = ascii("UNIF");
    data.extend_from_slice(&[0u8; 28]); // revision/expansion
    data
}

#[test]
fn zip_reads_first_nes_entry() {
    let dir = TempDirGuard::new("zip_first");
    let path = dir.join("roms.zip");
    let rom = nrom_image();

    {
        let file = std::fs::File::create(&path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        zip.start_file("readme.txt", options).unwrap();
        zip.write_all(b"hello").unwrap();
        zip.start_file("game.nes", options).unwrap();
        zip.write_all(&rom).unwrap();
        zip.finish().unwrap();
    }

    let data = read_rom_bytes(&path).unwrap();
    assert_eq!(data.len(), rom.len());
    assert_eq!(data[0], b'N');
}

#[test]
fn zip_without_rom_fails_loudly() {
    let dir = TempDirGuard::new("zip_empty");
    let path = dir.join("empty.zip");
    {
        let file = std::fs::File::create(&path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        zip.start_file("dir/", options).unwrap();
        zip.finish().unwrap();
    }
    assert!(read_rom_bytes(&path).is_err());
}

#[test]
fn ines_header_decodes_sizes_and_mapper() {
    let mut rom = nrom_image();
    rom[6] = 0x41; // vertical mirroring + mapper low nibble 4
    let cart = parse_ines(&rom, "synthetic.nes").unwrap();
    assert_eq!(cart.prg.len(), 2 * 16384);
    assert_eq!(cart.chr.len(), 8192);
    assert!(!cart.chr_is_ram);
    assert_eq!(cart.mirroring, Mirroring::Vertical);
    assert_eq!(cart.mapper_number, 4);
    assert!(cart.rom_crc32 != 0);
}

#[test]
fn ines_chr_ram_when_no_chr_banks() {
    let mut rom = nrom_image();
    rom[5] = 0; // no CHR banks -> 8 KiB CHR RAM
    let cart = parse_ines(&rom, "synthetic.nes").unwrap();
    assert!(cart.chr_is_ram);
    assert_eq!(cart.chr.len(), 8192);
}

#[test]
fn ines_trainer_is_split_out_of_prg() {
    let mut rom = vec![b'N', b'E', b'S', 0x1A, 2, 1, 0x04, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    rom.extend_from_slice(&[0x5Au8; 512]);
    rom.resize(16 + 512 + 2 * 16384 + 8192, 0);
    let cart = parse_ines(&rom, "trainer.nes").unwrap();
    assert!(cart.trainer);
    assert_eq!(cart.trainer_data.len(), 512);
    assert_eq!(cart.trainer_data[0], 0x5A);
    assert_eq!(cart.prg.len(), 2 * 16384);
}

#[test]
fn ines_nes2_exponent_form_matches_reference_decoder() {
    // NES 2.0: byte 9 low nibble $F selects exponent/multiplier notation.
    // lsb = 0b0000_0001 -> E=0, M=1 -> multiplier 3 -> returns
    // 2^0 * 3 = 3 bytes (it does NOT multiply by the bank size in this branch;
    // `RomLoader.DecodeRomSize` returns the raw value). Reproduced verbatim so
    // Header parsing is pinned here so any behavioral change is a
    // deliberate decision rather than a silent divergence.
    let mut rom = vec![b'N', b'E', b'S', 0x1A, 0x01, 1, 0, 0x08, 0, 0x0F, 0, 0, 0, 0, 0, 0];
    rom.resize(16 + 3 + 8192, 0);
    let cart = parse_ines(&rom, "nes2.nes").unwrap();
    assert!(cart.nes2);
    assert_eq!(cart.prg.len(), 3);
    assert_eq!(cart.submapper, 0);
}

#[test]
fn headerless_firmware_fallback_requires_the_exact_name_and_size() {
    let raw = vec![0x5A; 512 * 1024];
    let cart = parse_ines(&raw, "firmware/sb2000.Bin").unwrap();
    assert_eq!((cart.mapper_number, cart.input_device), (602, 0x41));
    assert_eq!(cart.prg, raw);
    assert!(parse_ines(&raw, "firmware/other.BIN").is_err());
    assert!(parse_ines(&raw[..raw.len() - 1], "SB2000.BIN").is_err());

    // A real header takes precedence even when the filename and total size match.
    let mut rom = nrom_image();
    rom.resize(raw.len(), 0);
    assert_eq!(parse_ines(&rom, "SB2000.BIN").unwrap().mapper_number, 0);
}

#[test]
fn ines_rejects_bad_header() {
    assert!(parse_ines(&[0u8; 15], "short.nes").is_err());
    assert!(parse_ines(b"NOTNES\x1a\x00\x00\x00\x00\x00\x00\x00\x00\x00", "bad.nes").is_err());
}

fn build_unif(board: &str, mirroring: u8, with_chr: bool) -> Vec<u8> {
    let mut data = unif_header();
    push_chunk(&mut data, "MAPR", &ascii(board));
    push_chunk(&mut data, "MIRR", &[mirroring, 0, 0, 0]);
    let mut prg1 = vec![0u8; 16384];
    prg1[0] = 0xAB;
    push_chunk(&mut data, "PRG ", &prg1);
    push_chunk(&mut data, "PRG ", &vec![0u8; 16384]);
    if with_chr {
        let mut chr1 = vec![0u8; 8192];
        chr1[5] = 0xCD;
        push_chunk(&mut data, "CHR ", &chr1);
    }
    data
}

#[test]
fn unif_mmc3_board_parses_with_prg_chr_and_mirroring() {
    let data = build_unif("NES-MMC3 ", 1, true);
    let image = unif::parse(&data, "test.unf").unwrap();
    assert_eq!(image.board.mapper_number(), 4);
    assert_eq!(image.mirroring, Mirroring::Vertical);
    assert_eq!(image.prg.len(), 2 * 16384);
    assert_eq!(image.chr.len(), 8192);
    assert_eq!(image.prg[0], 0xAB);
    assert_eq!(image.chr[5], 0xCD);

    let cart = image.into_cart_data();
    assert_eq!(cart.mapper_number, 4);
    assert_eq!(cart.prg[0], 0xAB);
    assert_eq!(cart.chr[5], 0xCD);
}

#[test]
fn unif_unknown_board_fails_loudly() {
    let mut data = unif_header();
    push_chunk(&mut data, "MAPR", &ascii("BMC-SOMETHING-WEIRD "));
    push_chunk(&mut data, "PRG ", &vec![0u8; 16384]);
    let err = unif::parse(&data, "test.unf").unwrap_err();
    assert!(err.to_string().contains("not supported"));
}

#[test]
fn unif_without_prg_fails() {
    let mut data = unif_header();
    push_chunk(&mut data, "MAPR", &ascii("NROM"));
    assert!(unif::parse(&data, "test.unf").is_err());
}

#[test]
fn unif_chr_ram_when_no_chr_chips() {
    let data = build_unif("NROM", 0, false);
    let image = unif::parse(&data, "nrom.unf").unwrap();
    assert!(image.chr.is_empty());
    let cart = image.into_cart_data();
    assert!(cart.chr_is_ram);
    assert_eq!(cart.chr.len(), 8192);
}

#[test]
fn shared_accuracy_rom_is_readable() {
    // Sanity check that the shared testroms directory resolves from the test crate.
    let rom = std::fs::read(testrom_path("nestest.nes")).unwrap();
    let cart = parse_ines(&rom, "nestest.nes").unwrap();
    assert!(!cart.prg.is_empty());
}

#[test]
fn zip_full_load_through_cartridge() {
    let dir = TempDirGuard::new("zip_cart");
    let path = dir.join("cart.zip");
    let rom = nrom_image();
    {
        let file = std::fs::File::create(&path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        zip.start_file("game.nes", options).unwrap();
        zip.write_all(&rom).unwrap();
        zip.finish().unwrap();
    }

    let cart = yukines_core::rom::loader::load(&path, false).expect("ZIP loads through the loader");
    assert_eq!(cart.data.prg.len(), 2 * 16384);
    assert_eq!(cart.data.chr.len(), 8192);
    assert_eq!(cart.data.rom_path, path.to_string_lossy());
}

#[test]
fn unif_mmc3_board_loads_natively() {
    // Builds a minimal UNIF MMC3 test image.
    fn chunk(data: &mut Vec<u8>, id: &[u8; 4], payload: &[u8]) {
        data.extend_from_slice(id);
        let len = payload.len() as u32;
        data.extend_from_slice(&len.to_le_bytes());
        data.extend_from_slice(payload);
    }

    let mut data = Vec::new();
    data.extend_from_slice(b"UNIF");
    data.extend_from_slice(&[0u8; 28]); // revision/expansion

    chunk(&mut data, b"MAPR", b"NES-MMC3 ");
    chunk(&mut data, b"MIRR", &[1, 0, 0, 0]); // vertical

    // Each PRG chunk represents one ROM chip without a count prefix
    let mut prg1 = vec![0u8; 16384];
    prg1[0] = 0xAB;
    let prg2 = vec![0u8; 16384];
    chunk(&mut data, b"PRG ", &prg1);
    chunk(&mut data, b"PRG ", &prg2);
    let mut chr1 = vec![0u8; 8192];
    chr1[5] = 0xCD;
    chunk(&mut data, b"CHR ", &chr1);

    let cart = yukines_core::rom::unif::parse(&data, "test.unf").expect("UNIF loads");
    assert_eq!(4, cart.board.mapper_number());
    let cart = cart.into_cart_data();
    assert_eq!(yukines_core::ppu::Mirroring::Vertical, cart.mirroring);
    assert_eq!(2 * 16384, cart.prg.len());
    assert_eq!(8192, cart.chr.len());
    assert_eq!(0xAB, cart.prg[0]);
    assert_eq!(0xCD, cart.chr[5]);
}

#[test]
fn legacy_revisions_select_the_matching_board_and_region() {
    use yukines_core::rom::header_db::lookup_header;

    for (crc, canonical) in [
        (0xA762_2FBB, 0xA7B0_536C),
        (0xB8D3_A0DF, 0xE40B_4973),
        (0xE09A_CAE2, 0x4049_8C2C),
        (0x9259_26BC, 0x5F03_249F),
        (0xBE88_D80E, 0xEABB_B630),
        (0x22BD_BBA0, 0x62DD_E924),
        (0x45BC_0480, 0x62DD_E924),
        (0x51E9_CD33, 0xE4A2_91CE),
        (0x9F1D_65B8, 0xD786_38EC),
        (0x2611_F21F, 0xD786_38EC),
    ] {
        assert_eq!(
            lookup_header(crc).unwrap(),
            lookup_header(canonical).unwrap()
        );
    }
    let hero = lookup_header(0xC943_11BE).unwrap();
    assert_eq!(hero[4..8], [16, 0, 0x40, 8]);
    assert_eq!(hero[10..13], [7, 7, 3]);
}

#[test]
fn legacy_playchoice_instruction_rom_is_separate_from_the_game_chips() {
    use yukines_core::rom::header_db::lookup_header;

    for (short, full, chr, device) in [
        (0x0DE4_E22C, 0xBE19_1844, 1, 1),  // Baseball
        (0xFFF2_24B4, 0x1248_895C, 0, 1),  // Captain Skyhawk
        (0x4C9B_6D43, 0x9E09_371D, 1, 8),  // Duck Hunt
        (0x5BD2_5A65, 0xAA9A_34A4, 16, 1), // Odd Mario Bros. 3
        (0xE9B7_DBA7, 0x17EA_92A8, 16, 1), // Yo! Noid
    ] {
        let mut canonical = lookup_header(full).unwrap();
        assert_eq!(canonical[7] & 3, 2);
        assert_eq!(canonical[14], 3);
        canonical[14] = 1;
        let header = lookup_header(short).unwrap();
        assert_eq!(header, canonical);
        assert_eq!((header[5], header[15]), (chr, device));

        let mut rom = header.to_vec();
        let end = 16 + header[4] as usize * 16384 + chr as usize * 8192;
        rom.resize(end, 0);
        rom.extend([0x5A; 8192]);
        let cart = parse_ines(&rom, "renamed.nes").unwrap();
        assert_eq!(cart.console_type, 2);
        assert_eq!(cart.chr_rom_size, chr as usize * 8192);
        assert_eq!(cart.misc_rom, [0x5A; 8192]);
    }
    // The home release shares the entire PRG and CHR with the arcade game.
    let home = lookup_header(0x50D1_41FC).unwrap();
    assert_eq!((home[7] & 3, home[14]), (0, 0));
}

#[test]
fn malformed_nes2_corrections_require_both_header_and_payload() {
    use yukines_core::rom::header_db::lookup_nes2_correction;

    for (crc, board) in [
        (0x4D95_416E, [8, 0, 0x21]),
        (0x49E0_BD58, [16, 0, 0x21]),
        (0xBDA6_72A1, [16, 0, 0x21]),
        (0xD975_1295, [8, 16, 0x10]),
    ] {
        let mut h = *b"NES\x1A\x08\x00\x21\x0A\x00\x00\x00\x07\x00\x02\x00\x00";
        h[4..7].copy_from_slice(&board);
        let mut expected = h;
        expected[7] = 8;
        expected[13] = 0;
        assert_eq!(lookup_nes2_correction(&h, || crc), Some(expected));
        assert_eq!(lookup_nes2_correction(&h, || crc ^ 1), None);
        for byte in 4..16 {
            let mut other = h;
            other[byte] ^= 1;
            assert_eq!(lookup_nes2_correction(&other, || crc), None);
        }
    }

    let mut sonic = yukines_core::rom::header_db::lookup_header(0xA4AF_5B7B).unwrap();
    assert_eq!(sonic[6], 0xB1);
    assert_eq!(lookup_nes2_correction(&sonic, || unreachable!()), None);
    let expected = sonic;
    sonic[6] = 0xB0;
    assert_eq!(lookup_nes2_correction(&sonic, || 0xA4AF_5B7B), Some(expected));
    assert_eq!(lookup_nes2_correction(&sonic, || 0xA4AF_5B7A), None);

    let mut h = *b"NES\x1A\x00\x00\x50\x88\x01\x12\x00\x00\x00\x00\x00\x00";
    let corrected = lookup_nes2_correction(&h, || 0xC4B9_4BD5).unwrap();
    assert_eq!(corrected[4..10], [32, 32, 0x50, 0x88, 1, 0]);
    assert_eq!(lookup_nes2_correction(&h, || 0xC4B9_4BD4), None);
    h[8] = 0x11;
    assert_eq!(lookup_nes2_correction(&h, || 0xC4B9_4BD5), None);
}

#[test]
fn playchoice_identification_respects_the_image_and_explicit_console() {
    let mut rom = nrom_image();
    rom.extend([0x55; 8192]);
    let cart = parse_ines(&rom, "3 PlayChoice-10 Arcade/1942 (PC10).nes").unwrap();
    assert_eq!(cart.console_type, 0);
    assert_eq!(cart.chr_rom_size, 8192);

    // Neither a missing instruction ROM nor a reserved byte alone overrides
    // the console. The known malformed headers also require matching PRG/CHR.
    rom[4..16].copy_from_slice(&[8, 0, 0x21, 0x0A, 0, 0, 0, 7, 0, 2, 0, 0]);
    rom.resize(16 + 8 * 16384, 0);
    for code in [0, 2] {
        rom[13] = code;
        let cart = parse_ines(&rom, "Castlevania Improved Controls.nes").unwrap();
        assert_eq!(cart.console_type, 2);
        assert!(cart.misc_rom.is_empty());
    }
}

#[test]
fn nes20db_lookup_and_bad_dump_nrom_chr_ram() {
    use yukines_core::ppu::Mirroring;
    use yukines_core::rom::header_db;

    assert!(header_db::record_count() >= 20_000);

    // Buzz & Waldog -> Mapper 156, 128K PRG, 128K CHR, 8K PRG-RAM, Horizontal.
    let buzz = header_db::lookup_header(0xCCC0_3440).expect("Buzz & Waldog in nes20db");
    let mut buzz_img = buzz.to_vec();
    buzz_img.resize(16 + 128 * 1024 + 128 * 1024, 0);
    let buzz_cart = parse_ines(&buzz_img, "buzz.nes").unwrap();
    assert_eq!(buzz_cart.mapper_number, 156);
    assert_eq!(buzz_cart.prg_ram_size, 8192);
    assert_eq!(buzz_cart.mirroring, Mirroring::Horizontal);

    // Death Race -> Mapper 144, 64K PRG, 64K CHR, Vertical.
    let death = header_db::lookup_header(0x5CAA_3E61).expect("Death Race in nes20db");
    let mut death_img = death.to_vec();
    death_img.resize(16 + 64 * 1024 + 64 * 1024, 0);
    let death_cart = parse_ines(&death_img, "death.nes").unwrap();
    assert_eq!(death_cart.mapper_number, 144);
    assert_eq!(death_cart.mirroring, Mirroring::Vertical);

    // Chuugoku Taitei -> Mapper 512, battery + 8K PRG-NVRAM + 8K CHR-RAM.
    let chuugoku = header_db::lookup_header(0x0370_06F7).expect("Chuugoku Taitei in nes20db");
    let mut chuugoku_img = chuugoku.to_vec();
    chuugoku_img.resize(16 + 256 * 1024 + 128 * 1024, 0);
    let chuugoku_cart = parse_ines(&chuugoku_img, "chuugoku.nes").unwrap();
    assert_eq!(chuugoku_cart.mapper_number, 512);
    assert!(chuugoku_cart.battery);
    assert_eq!(chuugoku_cart.prg_ram_save_size, 8192);
    assert_eq!(chuugoku_cart.chr_ram_size, 8192);
    assert_eq!(chuugoku_cart.mirroring, Mirroring::Horizontal);

    // AV Super Real Pachinko -> Mapper 79, 64K PRG, 64K CHR, Horizontal.
    let pachinko = header_db::lookup_header(0xD114_F544).expect("Pachinko in nes20db");
    let mut pachinko_img = pachinko.to_vec();
    pachinko_img.resize(16 + 64 * 1024 + 64 * 1024, 0);
    let pachinko_cart = parse_ines(&pachinko_img, "pachinko.nes").unwrap();
    assert_eq!(pachinko_cart.mapper_number, 79);
    assert_eq!(pachinko_cart.mirroring, Mirroring::Horizontal);

    // Wild Ball -> Mapper 0 with both 8K dummy CHR-ROM and 8K CHR-RAM; CHR-RAM wins.
    let wild = header_db::lookup_header(0x4233_B70E).expect("Wild Ball in nes20db");
    let mut wild_img = wild.to_vec();
    wild_img.resize(16 + 16 * 1024 + 8 * 1024, 0);
    let wild_cart = parse_ines(&wild_img, "wildball.nes").unwrap();
    assert_eq!(wild_cart.mapper_number, 0);
    assert!(wild_cart.chr_is_ram);
    assert_eq!(wild_cart.chr_rom_size, 0);
    assert_eq!(wild_cart.chr_ram_size, 8192);
    assert_eq!(wild_cart.mirroring, Mirroring::Vertical);

    // Unknown CRC returns None and unknown headerless bytes are rejected.
    assert!(header_db::lookup_header(0x0000_0000).is_none());
    assert!(parse_ines(&vec![0xEA; 24 * 1024], "unknown.nes").is_err());
}

#[test]
fn rfc1321_md5_vectors() {
    use yukines_core::rom::md5::digest;
    for (message, expected) in [
        ("", "d41d8cd98f00b204e9800998ecf8427e"),
        ("a", "0cc175b9c0f1b6a831c399e269772661"),
        ("abc", "900150983cd24fb0d6963f7d28e17f72"),
        ("message digest", "f96b697d7cb7938d525a2f31aaf161d0"),
        (
            "abcdefghijklmnopqrstuvwxyz",
            "c3fcd3d76192e4007dfb496cca67e13b",
        ),
        (
            "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789",
            "d174ab98d277d9f5a5611c2c9f419d9f",
        ),
        (
            "12345678901234567890123456789012345678901234567890123456789012345678901234567890",
            "57edf4a22be3c955ac49da2e2107b67a",
        ),
    ] {
        assert_eq!(
            format!(
                "{:032x}",
                u128::from_be_bytes(digest(&[(message.as_bytes(), 0)]))
            ),
            expected
        );
    }
}

#[test]
fn fm2_image_geometry_and_patch_identity() {
    fn check(rom: &[u8], expected: u128) {
        assert_eq!(
            parse_ines(rom, "test.nes").unwrap().fm2_rom_md5,
            Some(expected.to_be_bytes())
        );
    }
    let mut rom = nrom_image();
    rom[16..32784].fill(0x31);
    rom[32784..].fill(0x42);
    check(&rom, 0x337d0d51544c01ad74cde396f557fafa);
    let patched =
        yukines_core::rom::patcher::apply_ips(&rom, b"PATCH\x00\x00\x10\x00\x010EOF").unwrap();
    check(&patched, 0xa7dd1541fd8b2c3af3c0c6efd0c2508b);
    let mut trainer = rom.clone();
    trainer[6] = 4;
    trainer.splice(16..16, [0x76; 512]);
    check(&trainer, 0x337d0d51544c01ad74cde396f557fafa);
    rom[5] = 0;
    check(&rom, 0x3e03cfdc5504d0e78ab45ef8fc3e63d1);
    rom[4] = 3;
    rom[5] = 3;
    rom.truncate(16);
    rom.extend([0x31; 49152]);
    rom.extend([0x42; 24576]);
    check(&rom, 0x098677baeeaf3b668b35dde892970ef9);
    rom[7] = 8;
    check(&rom, 0x098677baeeaf3b668b35dde892970ef9);
    rom[4] = (14 << 2) | 1;
    rom[5] = (13 << 2) | 1;
    rom[9] = 0xff;
    rom[14] = 1;
    rom.extend(b"misc");
    check(&rom, 0x608560d41aa538cbe296ab86023baaae);
    rom[4] = 31 << 2;
    assert!(parse_ines(&rom, "huge.nes").is_err());
    let mut short = nrom_image();
    short.truncate(16 + 32768 + 7);
    check(&short, 0x43cacc6dc5806bb6a458ece054360d3a);
    short.truncate(16 + 7);
    check(&short, 0x658fc5eb150c0253b89e5942f273d696);
    short[4] = 0;
    short[5] = 0;
    check(&short, 0x9cd8924502dc6df5d912d453bf31c39d);
    let unif = build_unif("NES-MMC3 ", 0, true);
    assert_eq!(
        unif::parse(&unif, "test.unf")
            .unwrap()
            .into_cart_data()
            .fm2_rom_md5,
        None
    );
}

/// Exercise each distinct database layout with zero-filled chips. This
/// checks container decoding and board construction independently of
/// game code, CRC-specific fixes or external firmware.
#[test]
#[ignore = "streams over 6 GiB of synthetic chip data, run with --release"]
fn nes20db_header_layouts_load_and_power_on() {
    use std::collections::BTreeSet;
    use yukines_core::rom::{header_db, loader};

    fn bytes(low: u8, high: u8, unit: usize) -> usize {
        if high == 15 {
            (1usize << (low >> 2)) * usize::from(2 * (low & 3) + 1)
        } else {
            (usize::from(low) | (usize::from(high) << 8)) * unit
        }
    }

    let database = include_bytes!("../../yukines-core/src/rom/nes20db.bin");
    let mut layouts = BTreeSet::new();
    let mut boards = BTreeSet::new();
    let mut numbers = BTreeSet::new();
    for row in database.chunks_exact(16) {
        let crc = u32::from_le_bytes(row[..4].try_into().unwrap());
        let h = header_db::lookup_header(crc).unwrap();
        let mut expected = *row.first_chunk::<16>().unwrap();
        expected[..4].copy_from_slice(b"NES\x1a");
        if crc == 0xA4AF_5B7B {
            // Super Mario & Sonik 2 rev0 overrides only the database mirroring bit.
            expected[6] |= 1;
        }
        assert_eq!(h, expected, "database key {crc:08X}");
        if !layouts.insert(h) {
            continue;
        }
        let prg = bytes(h[4], h[9] & 15, 16384);
        let chr = bytes(h[5], h[9] >> 4, 8192);
        let trainer = if h[6] & 4 == 0 { 0 } else { 512 };
        // Byte 14 records only a count. Provide a dummy page for the
        // auxiliary chips, whose lengths are board-specific.
        let misc = if h[14] & 3 == 0 { 0 } else { 4096 };
        let mut image = vec![0; 16 + trainer + prg + chr + misc];
        image[..16].copy_from_slice(&h);
        let mut cart = loader::load_from_bytes_with_battery(&image, "layout.nes", false)
            .unwrap_or_else(|err| panic!("header for {crc:08X} {h:02X?}: {err}"));
        drop(image);
        cart.power_on();
        let id = u16::from((h[6] >> 4) | (h[7] & 0xF0)) | (u16::from(h[8] & 15) << 8);
        assert_eq!(cart.data.mapper_number, id);
        assert_eq!(cart.data.submapper, h[8] >> 4);
        let _ = cart.cpu_read(0xFFFC, &Default::default());
        let _ = cart.ppu_read(0, &Default::default());
        numbers.insert(id);
        boards.insert((id, h[8] >> 4));
    }
    assert_eq!(database.len(), header_db::record_count() * 16);
    assert!(!layouts.is_empty());
    eprintln!(
        "{} records, {} layouts, {} mappers, {} mapper/submapper pairs",
        header_db::record_count(),
        layouts.len(),
        numbers.len(),
        boards.len()
    );
}
