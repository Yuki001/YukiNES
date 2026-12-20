//! Seven-game reset multicart.

use yukines_tests::nes2_spec::assert_case_passes;

#[test]
fn m3927_seven_reset_slots() {
    assert_case_passes("extended/mapper_3927.json", "m3927_seven_reset_slots");
}

#[test]
fn m3927_latch_state() {
    assert_case_passes("extended/mapper_3927.json", "m3927_latch_state");
}

#[test]
fn mixed_size_games_reorder_only_on_an_exact_match() {
    use yukines_core::mappers::private::mapper3927::ordered_chip;
    use yukines_core::rom::patcher::crc32;

    const PAGE: usize = 32 * 1024;
    let original: Vec<_> = (0..16u8)
        .flat_map(|i| std::iter::repeat_n(i, PAGE))
        .collect();
    let expected = crc32(&[&original]);
    let mut dump = Vec::new();
    for slots in [13..14, 4..8, 15..16, 0..4, 12..13, 8..12, 14..15] {
        dump.extend_from_slice(&original[slots.start * PAGE..slots.end * PAGE]);
    }
    assert_eq!(
        ordered_chip(&dump, expected).as_deref(),
        Some(original.as_slice())
    );
    dump[PAGE + 9] ^= 1;
    assert!(ordered_chip(&dump, expected).is_none());
    assert!(ordered_chip(&dump[..PAGE], expected).is_none());
}

#[test]
fn private_number_only_applies_to_the_seven_game_layout() {
    use yukines_core::{error::EmuError, rom::loader};
    use yukines_tests::synthetic_rom::{build, Spec};
    for (submapper, prg_banks16k, chr_banks8k) in [(1, 32, 64), (0, 16, 64), (0, 32, 0)] {
        let rom = build(Spec {
            mapper: 3927,
            submapper,
            prg_banks16k,
            chr_banks8k,
            ..Spec::default()
        });
        assert!(matches!(
            loader::load_from_bytes_with_battery(&rom, "3927.nes", false),
            Err(EmuError::UnsupportedMapper(3927))
        ));
    }
}
