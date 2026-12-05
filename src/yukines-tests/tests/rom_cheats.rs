//! Cheat codecs and CPU-read patching (P1, T02).
//!
//! The two cases that need a live `Bus` (`RamCheat_PatchesCpuRead`,
//! `RomCheat_RespectsCompare`) land with the bus in P2/T08; the codec and
//! format cases run here.

use yukines_core::bus::Bus;
use yukines_core::machine::Machine;
use yukines_core::mappers::m000_099::mapper000::MapperNrom;
use yukines_core::rom::{CartData, Cartridge, Cheat, CheatFile, CheatPatcher, GameGenie, ProActionRocky};

#[test]
fn game_genie_decode_known_code() {
    let c = GameGenie::decode("SXIOPO").expect("known code decodes");
    assert!(c.address >= 0x8000);
    assert!(!c.has_compare);
    assert_eq!(GameGenie::encode(&c), "SXIOPO");
}

#[test]
fn game_genie_decode_encode_round_trips() {
    // canonical codes: 6-letter codes must have 3rd letter in {A,P,Z,L,G,I,T,Y}
    // (bit 3 of the 3rd nibble distinguishes 6- vs 8-letter form)
    for code in ["SXIOPO", "GZUXNGEI", "APZLGK", "AAAZZZ", "NNNNNNNN"] {
        let c = GameGenie::decode(code).expect("canonical code decodes");
        assert_eq!(GameGenie::encode(&c), code, "code {code}");
    }

    // non-canonical codes canonicalize: decode(encode(decode(x))) == decode(x)
    for code in ["TEKELE", "EKELELEL"] {
        let a = GameGenie::decode(code).expect("code decodes");
        let canonical = GameGenie::encode(&a);
        let b = GameGenie::decode(&canonical).expect("canonical code decodes");
        assert_eq!(a.address, b.address);
        assert_eq!(a.value, b.value);
        assert_eq!(a.has_compare, b.has_compare);
        assert_eq!(a.compare, b.compare);
    }
}

#[test]
fn game_genie_rejects_bad_codes() {
    assert!(GameGenie::decode("").is_none());
    assert!(GameGenie::decode("ABC").is_none());
    assert!(GameGenie::decode("12345Z").is_none());
}

#[test]
fn rocky_decode_encode_round_trips() {
    // The Game Genie encoder never sets bit 0 of the output, so odd codes
    // canonicalize to the even form: decode(encode(decode(x))) == decode(x).
    for code in ["01234567", "89ABCDEF", "DEADBEEF", "00000000", "FFFFFFFF"] {
        let c = ProActionRocky::decode(code).expect("code decodes");
        assert!(c.has_compare);
        assert!(c.address >= 0x8000);
        let canonical = ProActionRocky::encode(&c);
        let back = ProActionRocky::decode(&canonical).expect("canonical code decodes");
        assert_eq!(c.address, back.address);
        assert_eq!(c.value, back.value);
        assert_eq!(c.compare, back.compare);
    }
}

#[test]
fn rocky_rejects_bad_codes() {
    assert!(ProActionRocky::decode("XYZ12345").is_none());
    assert!(ProActionRocky::decode("1234").is_none());
}

#[test]
fn cht_file_line_round_trips() {
    let c = Cheat {
        enabled: true,
        address: 0x9234,
        value: 0xBB,
        has_compare: true,
        compare: 0xAA,
        description: "test cheat".to_string(),
    };
    let line = CheatFile::format_line(&c);
    assert_eq!(line, "1;9234;BB;AA;test cheat");
    let back = CheatFile::parse_line(&line).expect("line parses");
    assert_eq!(back, c);
    assert!(CheatFile::parse_line("1;1234").is_none());
}

#[test]
fn patcher_matches_ram_rom_and_wram_windows() {
    let ram = Cheat::new(0x42, 0x99);
    assert_eq!(CheatPatcher::apply(&[ram.clone()], 0x0042, 0x55), 0x99);
    // mirrored through the 2KB RAM mirrors
    assert_eq!(CheatPatcher::apply(&[ram.clone()], 0x0842, 0x55), 0x99);
    assert_eq!(CheatPatcher::apply(&[ram], 0x2042, 0x55), 0x55);

    let mut rom = Cheat::new(0x9234, 0xBB);
    rom.has_compare = true;
    rom.compare = 0xAA;
    assert_eq!(CheatPatcher::apply(&[rom.clone()], 0x9234, 0xAA), 0xBB);
    assert_eq!(CheatPatcher::apply(&[rom.clone()], 0x9234, 0x00), 0x00);
    rom.has_compare = false;
    assert_eq!(CheatPatcher::apply(&[rom], 0x9234, 0x00), 0xBB);

    // WRAM cheats store the masked offset ($6000-$7FFF compares against addr & 0x1FFF).
    let mut wram = Cheat::new(0x0123, 0x77);
    assert_eq!(CheatPatcher::apply(&[wram.clone()], 0x6123, 0x00), 0x77);
    assert_eq!(CheatPatcher::apply(&[wram.clone()], 0x8123, 0x00), 0x00);
    wram.enabled = false;
    assert_eq!(CheatPatcher::apply(&[wram], 0x6123, 0x00), 0x00);
}

fn nrom_bus(prg: Vec<u8>, chr: Vec<u8>) -> Bus {
    let data = CartData {
        prg,
        chr,
        mapper_number: 0,
        ..CartData::default()
    };
    let cart = Cartridge::new(data, Box::new(MapperNrom::new()));
    Bus::new(cart, None, Machine::Ntsc)
}

#[test]
fn ram_cheat_patches_cpu_read() {
    let mut bus = nrom_bus(vec![0u8; 32768], vec![0u8; 8192]);

    bus.cpu_write(0x0042, 0x55, 0); // RAM[$42] = 0x55
    assert_eq!(bus.cpu_read(0x0042, 0), 0x55);

    bus.cart.data.cheats.push(Cheat::new(0x42, 0x99));
    assert_eq!(bus.cpu_read(0x0042, 0), 0x99);

    // mirrored through the 2KB RAM mirrors
    assert_eq!(bus.cpu_read(0x0842, 0), 0x99);

    bus.cart.data.cheats[0].enabled = false;
    assert_eq!(bus.cpu_read(0x0042, 0), 0x55);
}

#[test]
fn rom_cheat_respects_compare() {
    let mut prg = vec![0u8; 32768];
    prg[0x1234 & 0x7FFF] = 0xAA;
    let mut bus = nrom_bus(prg, vec![0u8; 8192]);

    // wrong compare: no patch
    bus.cart.data.cheats.push(Cheat {
        address: 0x9234,
        value: 0xBB,
        has_compare: true,
        compare: 0x00,
        ..Cheat::default()
    });
    assert_eq!(bus.cpu_read(0x9234, 0), 0xAA);

    // matching compare: patched
    bus.cart.data.cheats[0].compare = 0xAA;
    assert_eq!(bus.cpu_read(0x9234, 0), 0xBB);

    // no compare: always patched
    bus.cart.data.cheats[0].has_compare = false;
    bus.cart.data.prg[0x1234 & 0x7FFF] = 0x77;
    assert_eq!(bus.cpu_read(0x9234, 0), 0xBB);
}
