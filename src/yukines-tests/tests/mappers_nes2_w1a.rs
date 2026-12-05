//! NES 2.0 mapper batch `W1A` — latch multicarts (25 mappers, 34 cases).
//!
//! Every case is the exact declarative case that passes on the real
//! declarative mapper test suite,
//! replayed through the shared executor in `yukines_tests::nes2_spec`: the same
//! synthetic NES 2.0 image, the same white-box steps, plus a save-state round
//! trip at the end of each case.
//!
//! One `#[test]` per case keeps `cargo test` parallel-friendly and pins a
//! failure to a single mapper path.

use yukines_tests::nes2_spec;

const CASES: &str = "w1a.json";

/// Guards that the shared case file still holds exactly the verified W1A set
/// (a silently added or renamed case must update this list).
#[test]
fn w1a_declares_every_case() {
    let batch = nes2_spec::load_batch(CASES).expect("w1a.json loads");
    assert_eq!(batch.batch, "W1A");
    assert_eq!(batch.names(), W1A_CASES.to_vec());
}

/// Case names in file order.
const W1A_CASES: [&str; 34] = [
    "m261_nrom_modes_and_reset",
    "m271_data_latch",
    "m288_dip_or_and_reset_wrap",
    "m290_split_address_fields",
    "m299_chr_group_and_mirror",
    "m300_shared_prg_chr_bank",
    "m336_sub0_default_latch",
    "m336_sub1_rom_wins_d3",
    "m336_sub2_d3_mirroring",
    "m338_shared_prg_chr_and_a3_mirror",
    "m349_nrom_and_unrom_modes",
    "m381_reset_group_retains_latch",
    "m381_fresh_cart_group",
    "m385_address_latch",
    "m402_prg_modes_and_persistent_6000_window",
    "m409_c000_cfff_address_decode",
    "m409_large_prg_and_four_screen",
    "m415_low_prg_window_and_mirror",
    "m429_direct_chr_and_reset",
    "m429_sub1_full_chr_latch",
    "m429_sub2_chr_and_gate",
    "m435_sub0_dip_and_chr_protect",
    "m435_sub1_dip_and_chr_protect",
    "m459_prg_modes_and_chr_gate",
    "m462_outer_register_and_four_mirror_modes",
    "m464_mode_split_and_ram_reset",
    "m477_bus_conflict_depends_on_previous_latch",
    "m481_prg_group_and_unmapped_wram",
    "m488_dip_replaces_low_nibble",
    "m517_sub0_unrom_data_latch",
    "m517_sub1_unrom_data_latch",
    "m517_sub2_and_bus_conflict",
    "m538_bank_table_decode_and_fds_wave_ram",
    "m541_c000_ffff_address_decode",
];

macro_rules! nes2_cases {
    ($( $name:ident ),* $(,)?) => {
        $(
            #[test]
            fn $name() {
                nes2_spec::assert_case_passes(CASES, stringify!($name));
            }
        )*
    };
}

nes2_cases! {
    m261_nrom_modes_and_reset,
    m271_data_latch,
    m288_dip_or_and_reset_wrap,
    m290_split_address_fields,
    m299_chr_group_and_mirror,
    m300_shared_prg_chr_bank,
    m336_sub0_default_latch,
    m336_sub1_rom_wins_d3,
    m336_sub2_d3_mirroring,
    m338_shared_prg_chr_and_a3_mirror,
    m349_nrom_and_unrom_modes,
    m381_reset_group_retains_latch,
    m381_fresh_cart_group,
    m385_address_latch,
    m402_prg_modes_and_persistent_6000_window,
    m409_c000_cfff_address_decode,
    m409_large_prg_and_four_screen,
    m415_low_prg_window_and_mirror,
    m429_direct_chr_and_reset,
    m429_sub1_full_chr_latch,
    m429_sub2_chr_and_gate,
    m435_sub0_dip_and_chr_protect,
    m435_sub1_dip_and_chr_protect,
    m459_prg_modes_and_chr_gate,
    m462_outer_register_and_four_mirror_modes,
    m464_mode_split_and_ram_reset,
    m477_bus_conflict_depends_on_previous_latch,
    m481_prg_group_and_unmapped_wram,
    m488_dip_replaces_low_nibble,
    m517_sub0_unrom_data_latch,
    m517_sub1_unrom_data_latch,
    m517_sub2_and_bus_conflict,
    m538_bank_table_decode_and_fds_wave_ram,
    m541_c000_ffff_address_decode,
}
