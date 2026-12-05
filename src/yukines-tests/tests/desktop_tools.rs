use yukines_bridge::tools::{CheatFile, GameGenie, InesHeader, Palette, ProActionRocky};

#[test]
fn editor_headers_round_trip_without_allocating_rom_payload() {
    let mut legacy = *b"NES\x1a\x01\x01\x25\x10\x01\x00\x00\x00\x00\x00\x00\x00";
    let header = InesHeader::parse(&legacy).unwrap();
    assert_eq!(header.mapper, 0x12);
    assert_eq!(header.build().unwrap(), legacy);
    assert_eq!(header.minimum_image_len().unwrap(), 16 + 512 + 16384 + 8192);
    assert!(header.validate_image_len(16).is_err());

    legacy[7] |= 8;
    legacy[8] = 0x4b;
    legacy[9] = 0x0f;
    legacy[4] = 16 << 2 | 1;
    let header = InesHeader::parse(&legacy).unwrap();
    assert_eq!(header.mapper, 0xb12);
    assert_eq!(header.submapper, 4);
    assert_eq!(
        header.minimum_image_len().unwrap(),
        16 + 512 + 196608 + 8192
    );
    assert_eq!(header.build().unwrap(), legacy);
    assert!(InesHeader {
        submapper: 16,
        ..header
    }
    .build()
    .is_err());
    assert!(InesHeader::parse(&legacy[..15]).is_err());
    legacy[4] = 0xff;
    assert!(InesHeader::parse(&legacy).is_err());
}

#[test]
fn desktop_tools_expose_the_core_cheat_and_palette_formats() {
    let cheat = GameGenie::decode("SXIOPO").unwrap();
    assert_eq!(GameGenie::encode(&cheat), "SXIOPO");
    let line = CheatFile::format_line(&cheat);
    assert_eq!(
        CheatFile::format_line(&CheatFile::parse_line(&line).unwrap()),
        line
    );
    let compared = GameGenie::decode("GZUXNGEI").unwrap();
    let rocky = ProActionRocky::decode(&ProActionRocky::encode(&compared)).unwrap();
    assert_eq!(
        (rocky.address, rocky.value, rocky.compare),
        (compared.address, compared.value, compared.compare)
    );
    let palette = Palette::default();
    assert_eq!(palette.to_pal_file().len(), 192);
    assert_ne!(
        palette.monochrome().to_pal_file(),
        palette.green().to_pal_file()
    );
}
