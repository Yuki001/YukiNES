//! Reset- and address-selected MMC1 multicarts.

use yukines_core::Emulator;
use yukines_tests::nes2_spec::assert_case_passes;
use yukines_tests::synthetic_rom::{build, Spec};

#[test]
fn m374_eight_and_sixteen_games() {
    for name in ["m374_eight", "m374_sixteen"] {
        assert_case_passes("extended/mapper_374.json", name);
    }
}

#[test]
fn m374_reset_vectors_and_state_follow_the_smaller_rom() {
    const SIZE: usize = 128 * 1024;
    for (prg, chr, games) in [(4, 4, 4), (8, 8, 8), (16, 16, 16), (16, 8, 8), (4, 16, 4)] {
        let mut rom = build(Spec {
            mapper: 374,
            prg_banks16k: prg * 8,
            chr_banks8k: chr * 16,
            ..Spec::default()
        });
        if chr == 16 {
            rom[9] = 0x10; // 256 CHR banks, high size bit in the NES 2.0 header.
        }
        for i in 0..games {
            // Each game has a distinct reset vector and CHR marker.
            let vector = 16 + (i + 1) * SIZE - 4;
            rom[vector..vector + 2].copy_from_slice(&(0xc000 + i as u16).to_le_bytes());
            rom[16 + (prg + i) * SIZE + 1] = i as u8;
        }
        let boot = || {
            let mut e = Emulator::new();
            e.config.auto_patch = false;
            e.load_rom_from_bytes(&rom, "374.nes").unwrap();
            e
        };
        let check = |e: &mut Emulator, game: usize| {
            assert_eq!(e.cpu().pc, 0xc000 + game as u16);
            assert_eq!(e.bus().peek(0x8000), (game * 16) as u8);
            assert_eq!(e.cart_mut().ppu_read(1, &Default::default()), game as u8);
        };
        let mut e = boot();
        for i in 0..games {
            check(&mut e, i);
            if i == games - 2 {
                let saved = e.save_state().unwrap();
                e = boot();
                e.load_state(&saved).unwrap();
                check(&mut e, i);
            }
            e.soft_reset();
        }
        check(&mut e, 0);
        e.soft_reset();
        e.reset();
        check(&mut e, 0);
    }
}

#[test]
fn m752_cm9309() {
    assert_case_passes("extended/mapper_legacy_mmc1.json", "m752_cm9309");
}

#[test]
fn m766_fc41() {
    assert_case_passes("extended/mapper_legacy_mmc1.json", "m766_fc41");
}
