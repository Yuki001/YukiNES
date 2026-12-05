//! NES 2.0 mapper batch `W1BB` — 30 discrete latch multicarts (34 cases).
//!
//! Every case is the exact declarative case that passes on the real
//! declarative mapper test suite,
//! replayed through the shared executor in `yukines_tests::nes2_spec`: the same
//! synthetic NES 2.0 image, the same white-box steps (including the
//! `PPU_hook` calls the reference runner performs on CHR/nametable accesses),
//! plus a save-state round trip at the end of each case.
//!
//! One `#[test]` per case keeps `cargo test` parallel-friendly and pins a
//! failure to a single mapper path.
//!
//! Mappers: 580, 581, 583, 585, 586, 589, 590, 591, 592, 599, 603, 606, 607, 608, 610, 611, 612, 619, 622, 623, 624, 625, 626, 627, 628, 632, 633, 634, 636, 639

use yukines_tests::nes2_spec;

const CASES: &str = "w1bb.json";

/// Case names in `w1bb.json`, in file order.
const W1BB_CASES: [&str; 34] = [
    "m580_prg_width_and_chr_bit_sources",
    "m581_a5_falling_edge_and_chr_protect",
    "m583_a7_edge_three_prg_modes",
    "m585_dip_a5_a6_gate_and_step",
    "m586_a3_width_and_mirroring",
    "m589_d3_falling_edge_and_two_chips",
    "m590_d3_width_full_chr_latch",
    "m591_a2_a3_width_decode",
    "m592_sub0_prg_width_and_mirrors",
    "m592_sub1_prg_width_and_mirrors",
    "m599_prg24_chip_split_dip_and_lock",
    "m599_prg40_chip_split_dip_and_lock",
    "m603_address_only_prg_chr",
    "m606_unrom_anrom_and_extension_lock",
    "m607_outer_register_open_bus_and_prg_modes",
    "m608_a4_low_a3_high_address_enable",
    "m610_prg_width_and_chr_outer_register",
    "m611_a2_a3_width_and_fixed_mirror",
    "m612_reset_advances_prg_group",
    "m612_reset_counter_wraps_at_256",
    "m619_a12_width_and_a13_mirroring",
    "m622_a5_bank_bit_in_both_modes",
    "m623_outer_bit_selects_prg_layout",
    "m624_dip_address_substitution_and_width",
    "m625_scrambled_outer_bits_and_unrom_lock",
    "m626_a9_width_a8_rewired_low_bit",
    "m627_wram_0k_and_chr_address_fields",
    "m627_wram_2k_and_chr_address_fields",
    "m628_split_mirrored_and_wide_prg",
    "m632_a6_edge_and_conflict_data",
    "m633_exact_32_latch_exception",
    "m634_nonzero_power_and_reset_latch",
    "m636_prg_data_fields_and_eeprom_round_trip",
    "m639_a5_edge_and_two_data_fields",
];

/// Guards that the shared case file still holds exactly the verified W1BB set.
#[test]
fn w1bb_declares_every_case() {
    let batch = nes2_spec::load_batch(CASES).expect("w1bb.json loads");
    assert_eq!(batch.batch, "W1BB");
    assert_eq!(batch.names(), W1BB_CASES.to_vec());
}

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
    m580_prg_width_and_chr_bit_sources,
    m581_a5_falling_edge_and_chr_protect,
    m583_a7_edge_three_prg_modes,
    m585_dip_a5_a6_gate_and_step,
    m586_a3_width_and_mirroring,
    m589_d3_falling_edge_and_two_chips,
    m590_d3_width_full_chr_latch,
    m591_a2_a3_width_decode,
    m592_sub0_prg_width_and_mirrors,
    m592_sub1_prg_width_and_mirrors,
    m599_prg24_chip_split_dip_and_lock,
    m599_prg40_chip_split_dip_and_lock,
    m603_address_only_prg_chr,
    m606_unrom_anrom_and_extension_lock,
    m607_outer_register_open_bus_and_prg_modes,
    m608_a4_low_a3_high_address_enable,
    m610_prg_width_and_chr_outer_register,
    m611_a2_a3_width_and_fixed_mirror,
    m612_reset_advances_prg_group,
    m612_reset_counter_wraps_at_256,
    m619_a12_width_and_a13_mirroring,
    m622_a5_bank_bit_in_both_modes,
    m623_outer_bit_selects_prg_layout,
    m624_dip_address_substitution_and_width,
    m625_scrambled_outer_bits_and_unrom_lock,
    m626_a9_width_a8_rewired_low_bit,
    m627_wram_0k_and_chr_address_fields,
    m627_wram_2k_and_chr_address_fields,
    m628_split_mirrored_and_wide_prg,
    m632_a6_edge_and_conflict_data,
    m633_exact_32_latch_exception,
    m634_nonzero_power_and_reset_latch,
    m636_prg_data_fields_and_eeprom_round_trip,
    m639_a5_edge_and_two_data_fields,
}
