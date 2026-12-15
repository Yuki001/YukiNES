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
fn import_fceux_flags_and_hex_addresses() {
    let disabled = CheatFile::parse_line("S:6000:01:Test").unwrap();
    assert!(!disabled.enabled);
    assert_eq!(disabled.address, 0x6000);
    let report = CheatFile::parse(include_str!("../fixtures/cheats/fceux.cht"));
    assert_eq!(report.skipped, 0);
    let c = report.cheats;
    assert_eq!(c.len(), 5);
    assert!(c[0].enabled && !c[1].enabled && !c[2].enabled);
    assert_eq!((c[0].address, c[1].address), (0x42, 0x6001));
    assert_eq!((c[2].address, c[2].value, c[2].compare), (0x8123, 255, 10));
    assert_eq!(c[2].description, "Bonus: conditional");
    assert_eq!(c[3].address, 0xc012);
    assert!(c[4].has_compare && c[4].enabled);
}

#[test]
fn import_mesen_xml_and_json() {
    let report = CheatFile::parse(include_str!("../fixtures/cheats/mesen.cht"));
    assert_eq!(report.skipped, 0);
    let c = report.cheats;
    assert_eq!(c.len(), 3);
    assert_eq!((c[0].address, c[0].value, c[0].compare), (0x6042, 9, 1));
    assert_eq!(c[0].description, "Life & energy");
    assert!(!c[1].enabled);
    assert_eq!(GameGenie::encode(&c[1]), "SXIOPO");
    assert_eq!(c[2], ProActionRocky::decode("01234567").unwrap());

    let report = CheatFile::parse(r#"{"Cheats":[
        {"Type":"NesCustom","Codes":"0042:03:01\r\n6000:FF","Enabled":false,"Description":"体力"},
        {"Type":0,"Codes":"SXIOPO"},{"Type":"GbGameGenie","Codes":"SXIOPO"}
    ]}"#);
    assert_eq!(report.skipped, 1);
    assert_eq!(report.cheats.len(), 3);
    assert_eq!(report.cheats[0].compare, 1);
    assert_eq!(report.cheats[1].description, "体力");
    assert!(!report.cheats[1].enabled && report.cheats[2].enabled);
    assert!(CheatFile::parse("<cheats><cheat><address>42</address><value>09</value><isPrgOffset>true</isPrgOffset></cheat></cheats>").cheats.is_empty());
    let multi = r#"<cheats><cheat game="A"><genie>SXIOPO</genie></cheat><cheat game="B"><genie>GZUXNGEI</genie></cheat></cheats>"#;
    assert!(CheatFile::parse(multi).cheats.is_empty());
}

#[test]
fn import_retroarch_compound_codes_in_numeric_order() {
    let report = CheatFile::parse(include_str!("../fixtures/cheats/retroarch.cht"));
    assert_eq!(report.skipped, 0);
    let c = report.cheats;
    assert_eq!(c.len(), 4);
    assert!(!c[0].enabled && !c[1].enabled);
    assert_eq!(GameGenie::encode(&c[1]), "GZUXNGEI");
    assert_eq!(c[1].description, "Lives; bonus");
    assert_eq!(CheatFile::parse_line(&CheatFile::format_line(&c[1])).unwrap(), c[1]);
    assert!(c[2].enabled && c[3].has_compare);
    assert_eq!((c[2].address, c[3].compare, c[3].value), (0x42, 0x18, 0xea));

    let report = CheatFile::parse("\u{feff}cheat0_code = SXIOPO+invalid\ncheat1_address = 66\ncheat1_value = 42\ncheat1_enable = true\ncheat2_code = 2000:FF");
    assert_eq!(report.skipped, 2);
    assert_eq!(report.cheats, [Cheat::new(0x42,42)]);
    assert!(ProActionRocky::decode("123456é").is_none());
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

    // Low WRAM offsets must not alias internal RAM in either direction.
    let mut wram = Cheat::new(0x6123, 0x77);
    assert_eq!(CheatPatcher::apply(&[wram.clone()], 0x0123, 0), 0);
    assert_eq!(CheatPatcher::apply(&[Cheat::new(0x123, 7)], 0x6123, 0), 0);
    assert_eq!(CheatPatcher::apply(&[Cheat::new(0x1234, 7)], 0x7234, 0), 7);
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
