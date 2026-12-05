//! Game Genie BIOS parsing and register behaviour at the parser level.
//!
//! The two end-to-end cases (`BiosBootsThenUsesHardwareCodesAndCheatList`,
//! `InvalidBiosLeavesRunningMachineIntact`) need a running machine and land in
//! P3 with the rest of the Game Genie integration.

use yukines_core::ppu::Mirroring;
use yukines_core::rom::cheats::Cheat;
use yukines_core::Emulator;
use yukines_tests::TempDirGuard;
use yukines_core::rom::GameGenieBios;

/// Builds a minimal Game Genie iNES BIOS: 16 KiB PRG + 256-byte CHR.
fn ines_bios(mirroring_vertical: bool) -> Vec<u8> {
    let mut data = vec![b'N', b'E', b'S', 0x1A, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    if mirroring_vertical {
        data[6] = 1;
    }
    data.extend_from_slice(&[0xEAu8; 16384]);
    data.extend_from_slice(&[0x00u8; 256]);
    data
}

fn raw_bios() -> Vec<u8> {
    let mut data = vec![0xEAu8; 4096];
    data.extend_from_slice(&[0x5Au8; 256]);
    data
}

#[test]
fn loads_ines_and_raw_bios_images() {
    let bios = GameGenieBios::parse(&ines_bios(false)).unwrap();
    assert!(bios.booting());
    assert_eq!(bios.bios_mirroring(), Mirroring::Horizontal);
    assert_eq!(bios.read_prg(0), 0xEA);
    assert_eq!(bios.read_chr(0), 0x00);

    let vertical = GameGenieBios::parse(&ines_bios(true)).unwrap();
    assert_eq!(vertical.bios_mirroring(), Mirroring::Vertical);

    let raw = GameGenieBios::parse(&raw_bios()).unwrap();
    assert_eq!(raw.read_chr(0), 0x5A);
}

#[test]
fn rejects_wrong_sized_or_invalid_bios() {
    assert!(GameGenieBios::parse(&[0u8; 100]).is_err());
    let mut truncated = ines_bios(false);
    truncated.truncate(16 + 16384);
    assert!(GameGenieBios::parse(&truncated).is_err());
    let mut with_trainer = ines_bios(false);
    with_trainer[6] |= 0x04;
    assert!(GameGenieBios::parse(&with_trainer).is_err());
}

#[test]
fn registers_set_codes_and_connect_the_game() {
    let mut bios = GameGenieBios::parse(&ines_bios(false)).unwrap();
    // Code 1: address high ($8001) / address low ($8002) / compare / value.
    bios.write(0x8001, 0x12);
    bios.write(0x8002, 0x34);
    bios.write(0x8003, 0x99);
    bios.write(0x8004, 0xAB);
    let code = &bios.codes()[0];
    assert_eq!(code.address, 0x9234);
    assert_eq!(code.compare, 0x99);
    assert_eq!(code.value, 0xAB);

    // Control bits 4..6 DISABLE a code when set, so the reset value $71
    // (0b0111_0001) connects with all three codes disabled and no compare.
    bios.write(0x8000, 0);
    assert!(!bios.booting());
    assert!(bios.codes().iter().all(|c| !c.enabled));
    assert!(bios.codes().iter().all(|c| !c.has_compare));

    // Writes after booting are ignored.
    bios.write(0x8001, 0x55);
    bios.write(0x8000, 1);
    assert_eq!(bios.codes()[0].address, 0x9234);
    assert!(!bios.booting());
}

#[test]
fn control_byte_selects_enabled_and_compare_bits() {
    let mut bios = GameGenieBios::parse(&ines_bios(false)).unwrap();
    for (i, value) in [0x12u8, 0x34, 0x99, 0xAB].iter().enumerate() {
        bios.write(0x8001 + i as u16, *value);
    }

    // $60 = 0b0110_0000: bit4 clear -> code 0 enabled; bits 5/6 set -> codes 1
    // and 2 disabled; bits 1..3 clear -> no compare for any code.
    bios.write(0x8000, 0x60);
    bios.write(0x8000, 0);
    assert!(bios.codes()[0].enabled);
    assert!(!bios.codes()[1].enabled);
    assert!(!bios.codes()[2].enabled);
    assert!(bios.codes().iter().all(|c| !c.has_compare));
}

#[test]
fn control_compare_bits_select_compare_registers() {
    let mut bios = GameGenieBios::parse(&ines_bios(false)).unwrap();
    // $66 = 0b0110_0110: bit4 clear -> code 0 enabled, bits 5/6 set -> codes 1/2
    // disabled; compare bits 1 and 2 set -> codes 0 and 1 use compare.
    bios.write(0x8000, 0x66);
    bios.write(0x8000, 0);
    assert!(bios.codes()[0].enabled);
    assert!(!bios.codes()[1].enabled);
    assert!(bios.codes()[0].has_compare);
    assert!(bios.codes()[1].has_compare);
    assert!(!bios.codes()[2].has_compare);
}

#[test]
fn reset_restores_boot_state() {
    let mut bios = GameGenieBios::parse(&ines_bios(false)).unwrap();
    bios.write(0x8000, 0);
    assert!(!bios.booting());
    bios.reset();
    assert!(bios.booting());
    for code in bios.codes() {
        assert!(!code.enabled);
        assert_eq!(code.address, 0xFFFF);
        assert_eq!(code.value, 0xFF);
        assert_eq!(code.compare, 0xFF);
        assert!(!code.has_compare);
    }
}

#[test]
fn state_roundtrip_preserves_registers() {
    use yukines_core::savestate::{StateReader, StateWriter};

    let mut bios = GameGenieBios::parse(&ines_bios(false)).unwrap();
    bios.write(0x8001, 0x12);
    bios.write(0x8002, 0x34);
    bios.write(0x8003, 0x99);
    bios.write(0x8004, 0xAB);

    let mut w = StateWriter::new();
    bios.save_state(&mut w);
    let bytes = w.into_bytes();
    assert_eq!(bytes.len(), 1 + 1 + 3 * (1 + 2 + 1 + 1 + 1));

    let mut restored = GameGenieBios::parse(&ines_bios(false)).unwrap();
    let mut r = StateReader::new(&bytes);
    restored.load_state(&mut r).unwrap();
    assert!(restored.booting());
    assert_eq!(restored.codes()[0].address, 0x9234);
    assert_eq!(restored.codes()[0].compare, 0x99);
    assert_eq!(restored.codes()[0].value, 0xAB);
}

/// Builds a game image and a BIOS image in a temporary directory
/// .
fn genie_images(dir: &TempDirGuard) -> (String, String) {
    let game = dir.join("game.nes");
    let bios = dir.join("genie.nes");
    let mut game_image = vec![0u8; 16 + 16384 + 8192];
    let mut bios_image = vec![0u8; 16 + 16384 + 8192];
    for image in [&mut game_image, &mut bios_image] {
        image[0..4].copy_from_slice(b"NES\x1a");
        image[4] = 1;
        image[5] = 1;
    }
    game_image[16] = 0xA9;
    game_image[17] = 0x42;
    game_image[16 + 0x3FFC] = 0x00;
    game_image[16 + 0x3FFD] = 0x80;
    bios_image[16] = 0xEA;
    bios_image[16 + 0x0FFC] = 0x00;
    bios_image[16 + 0x0FFD] = 0x80;
    bios_image[16 + 16384] = 0x5A;
    std::fs::write(&game, game_image).unwrap();
    std::fs::write(&bios, bios_image).unwrap();
    (
        game.to_string_lossy().to_string(),
        bios.to_string_lossy().to_string(),
    )
}

#[test]
fn bios_boots_then_uses_hardware_codes_and_cheat_list() {
    let dir = TempDirGuard::new("gamegenie");
    let (game, bios) = genie_images(&dir);

    let mut emu = Emulator::new();
    emu.config.enable_game_genie = true;
    emu.config.game_genie_bios_path = bios;
    emu.load_rom(&game).unwrap();
    assert!(emu.bus().game_genie.as_ref().unwrap().booting());
    assert_eq!(0x8000, emu.cpu().pc);
    assert_eq!(0xEA, emu.bus_mut().cpu_read(0x8000, 0));
    // A cheat targeting the same address must not alter BIOS execution.
    emu.cart_mut().data.cheats.push(Cheat {
        address: 0x8000,
        value: 0x99,
        description: String::new(),
        has_compare: false,
        compare: 0,
        enabled: true,
    });
    assert_eq!(0xEA, emu.bus_mut().cpu_read(0x8000, 0));
    emu.cart_mut().data.cheats.clear();

    for (addr, value) in [
        (0x8001u16, 0x00u8),
        (0x8002, 0x01),
        (0x8003, 0x42),
        (0x8004, 0x55),
        (0x8005, 0x00),
        (0x8006, 0x00),
        (0x8007, 0xFF), // ignored without compare
        (0x8008, 0x77),
        (0x8000, 0x43), // code 1 compares; code 2 replaces unconditionally
    ] {
        emu.bus_mut().cpu_write(addr, value, 0);
    }
    emu.bus_mut().cpu_write(0x8000, 0x00, 0); // connect the game cartridge
    assert!(!emu.bus().game_genie.as_ref().unwrap().booting());
    assert_eq!(0x77, emu.bus_mut().cpu_read(0x8000, 0));
    assert_eq!(0x55, emu.bus_mut().cpu_read(0x8001, 0));
    emu.cart_mut().data.cheats.push(Cheat {
        address: 0x8001,
        value: 0x66,
        description: String::new(),
        has_compare: true,
        compare: 0x55,
        enabled: true,
    });
    assert_eq!(0x66, emu.bus_mut().cpu_read(0x8001, 0));

    let state = emu.save_state().unwrap();
    emu.reset();
    assert!(emu.bus().game_genie.as_ref().unwrap().booting());
    emu.load_state(&state).unwrap();
    assert!(!emu.bus().game_genie.as_ref().unwrap().booting());
    assert_eq!(0x66, emu.bus_mut().cpu_read(0x8001, 0));
}

#[test]
fn invalid_bios_leaves_running_machine_intact() {
    let dir = TempDirGuard::new("gamegenie_bad");
    let (game, bios) = genie_images(&dir);

    let mut emu = Emulator::new();
    emu.load_rom(&game).unwrap();
    let old_mapper = emu.cart().data.mapper_number;
    emu.config.enable_game_genie = true;
    emu.config.game_genie_bios_path = bios.clone();
    std::fs::write(&bios, [0u8; 42]).unwrap();
    assert!(emu.load_rom(&game).is_err());
    // the previously running machine is untouched
    assert_eq!(old_mapper, emu.cart().data.mapper_number);
    assert!(emu.bus().game_genie.is_none());
}
