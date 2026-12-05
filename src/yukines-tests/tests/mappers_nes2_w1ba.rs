//! NES 2.0 mapper batch `W1BA` — 34 discrete latch multicarts (46 cases).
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
//! Mappers: 265, 277, 285, 301, 340, 341, 343, 363, 378, 379, 400, 438, 439, 449, 453, 454, 482, 485, 489, 491, 492, 494, 500, 501, 502, 514, 549, 564, 573, 574, 575, 576, 577, 579

use yukines_tests::nes2_spec;

const CASES: &str = "w1ba.json";

/// Case names in `w1ba.json`, in file order.
const W1BA_CASES: [&str; 46] = [
    "m265_outer_address_lock",
    "m277_header_h_and_write_lock",
    "m277_header_v_and_write_lock",
    "m285_sub0_modes_and_dip",
    "m285_sub1_modes_and_dip",
    "m301_outer_register_reset_half",
    "m340_sub0_mirror_and_chr_protect",
    "m340_sub1_mirror_and_chr_protect",
    "m341_sub0_address_and_mirroring",
    "m341_sub1_address_and_mirroring",
    "m343_sub0_outer_register_and_conflicts",
    "m343_sub1_outer_register_and_conflicts",
    "m363_a4_edge_freezes_address",
    "m378_axrom_and_two_unrom_groups",
    "m379_gnrom_data_fields",
    "m400_exact_register_decode",
    "m438_sub0_nrom_and_dip",
    "m438_sub1_mixed_chr_reset_toggle",
    "m438_sub1_without_extra_chr_ram",
    "m438_sub2_nrom_and_dip",
    "m439_odd_even_register_and_latch_mask",
    "m449_sub0_modes_chr_and_pad",
    "m449_sub1_modes_chr_and_pad",
    "m449_sub2_modes_chr_and_pad",
    "m453_outer_locks_and_mirror_polarity",
    "m454_a14_unrom_entry_and_chr_protect",
    "m482_dip_gate_and_latch_modes",
    "m485_outer_register_and_four_mirror_modes",
    "m489_asymmetric_nametables_and_exact_mode_match",
    "m491_address_prg_data_chr",
    "m492_split_chr_address_bits",
    "m494_three_prg_modes_and_dip_open_bus",
    "m500_extension_lock_and_4k_rom",
    "m501_extension_lock_additive_prg",
    "m502_all_window_masks_modes_and_lock",
    "m514_ppu_nametable_hook_and_wram",
    "m514_small_battery_wram_and_chr_ram",
    "m549_low_prg_window_and_fds_reset",
    "m564_anrom_and_aorom_lock_masks",
    "m573_large_prg_open_bus_conflicts_and_lock",
    "m573_eight_banks_leave_a4_reads_enabled",
    "m574_nrom_anrom_aorom_and_partial_lock",
    "m575_two_address_bits_select_width",
    "m576_high_address_prg_width_and_chr",
    "m577_dip_bitwise_decode_and_reset_step",
    "m579_mixed_prg_modes_chr_protect_and_lock",
];

/// Guards that the shared case file still holds exactly the verified W1BA set.
#[test]
fn w1ba_declares_every_case() {
    let batch = nes2_spec::load_batch(CASES).expect("w1ba.json loads");
    assert_eq!(batch.batch, "W1BA");
    assert_eq!(batch.names(), W1BA_CASES.to_vec());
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
    m265_outer_address_lock,
    m277_header_h_and_write_lock,
    m277_header_v_and_write_lock,
    m285_sub0_modes_and_dip,
    m285_sub1_modes_and_dip,
    m301_outer_register_reset_half,
    m340_sub0_mirror_and_chr_protect,
    m340_sub1_mirror_and_chr_protect,
    m341_sub0_address_and_mirroring,
    m341_sub1_address_and_mirroring,
    m343_sub0_outer_register_and_conflicts,
    m343_sub1_outer_register_and_conflicts,
    m363_a4_edge_freezes_address,
    m378_axrom_and_two_unrom_groups,
    m379_gnrom_data_fields,
    m400_exact_register_decode,
    m438_sub0_nrom_and_dip,
    m438_sub1_mixed_chr_reset_toggle,
    m438_sub1_without_extra_chr_ram,
    m438_sub2_nrom_and_dip,
    m439_odd_even_register_and_latch_mask,
    m449_sub0_modes_chr_and_pad,
    m449_sub1_modes_chr_and_pad,
    m449_sub2_modes_chr_and_pad,
    m453_outer_locks_and_mirror_polarity,
    m454_a14_unrom_entry_and_chr_protect,
    m482_dip_gate_and_latch_modes,
    m485_outer_register_and_four_mirror_modes,
    m489_asymmetric_nametables_and_exact_mode_match,
    m491_address_prg_data_chr,
    m492_split_chr_address_bits,
    m494_three_prg_modes_and_dip_open_bus,
    m500_extension_lock_and_4k_rom,
    m501_extension_lock_additive_prg,
    m502_all_window_masks_modes_and_lock,
    m514_ppu_nametable_hook_and_wram,
    m514_small_battery_wram_and_chr_ram,
    m549_low_prg_window_and_fds_reset,
    m564_anrom_and_aorom_lock_masks,
    m573_large_prg_open_bus_conflicts_and_lock,
    m573_eight_banks_leave_a4_reads_enabled,
    m574_nrom_anrom_aorom_and_partial_lock,
    m575_two_address_bits_select_width,
    m576_high_address_prg_width_and_chr,
    m577_dip_bitwise_decode_and_reset_step,
    m579_mixed_prg_modes_chr_protect_and_lock,
}
