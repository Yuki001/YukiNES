//! NES 2.0 mapper batch `W6A` — 41 cases across the first 32 standalone
//! boards (custom/one-off hardware, batch 1/3).
//!
//! Every case is the exact declarative case that passes on the real
//! declarative mapper test suite,
//! replayed through the shared executor in `yukines_tests::nes2_spec`, plus a
//! save-state round trip at the end of each case.
//!
//! One `#[test]` per case keeps `cargo test` parallel-friendly and pins a
//! failure to a single mapper path.

use yukines_tests::nes2_spec;

const CASES: &str = "w6a.json";

/// Case names in `w6a.json`, in file order.
const W6A_CASES: [&str; 41] = [
    "m264_yoko_register_aliases_scratch_and_both_irq_clocks",
    "m264_sub2_removes_6000_read_gate",
    "m264_master_fighter_crc_ntsc_pad",
    "m264_master_fighter_crc_pal_pad",
    "m272_vrc_nibbles_pal_mirroring_and_pa13_irq",
    "m274_a13_a14_mode_and_fixed_80_block",
    "m274_non_power_of_two_prg_header_selects_lower_mask",
    "m280_sub0_menu_protection_and_unrom",
    "m280_sub1_menu_protection_and_unrom",
    "m280_32_prg_units_never_toggle_reset_mode",
    "m283_prg_17_units_6000_rom_and_unsynced_reset",
    "m283_prg_32_units_6000_rom_and_unsynced_reset",
    "m286_bs5_dip_masks_per_window_and_chr_retention",
    "m289_three_prg_modes_chr_write_protect_and_pad",
    "m293_three_write_regions_and_four_prg_layouts",
    "m294_a8_qualified_outer_latch_and_data_inner_bank",
    "m302_ks7057_eight_2k_windows_and_nibbles",
    "m303_ks7017_two_phase_banking_delayed_mirror_and_timer",
    "m304_smb2j_prg_6000_expansion_reads_and_timer",
    "m304_smb2j_chr_ram_configuration",
    "m305_ks7031_reversed_2k_prg_and_fds_audio",
    "m306_ks7016_decoded_address_and_forced_banks",
    "m307_ks7037_split_ram_rom_and_independent_nametables",
    "m309_lh51_8k_prg_window_mirror_and_fds_audio",
    "m310_k1053_four_prg_modes_and_chr_ram_protection",
    "m312_ks7013b_low_prg_high_mirror_and_reset",
    "m314_rom_four_registers_cnrom_nrom_and_unrom",
    "m314_ram_low_writes_alias_two_registers",
    "m319_hp898f_address_registers_chr_latch_and_reset_pad",
    "m320_outer_exact_page_and_two_inner_masks",
    "m324_farid_conflict_edge_lock_and_partial_reset",
    "m326_three_prg_eight_chr_and_per_page_nametables",
    "m328_rt01_reproducible_weak_bits_and_boundaries",
    "m329_edu2000_four_wram_banks_and_32k_prg",
    "m330_three_prg_eight_chr_custom_nt_and_15bit_irq",
    "m331_dual_4k_chr_and_two_prg_layouts",
    "m332_ws_cnrom_width_lock_and_three_reset_dips",
    "m335_ctc09_nrom_width_and_dual_register_lock",
    "m337_gamecard_split_latch_all_prg_modes_and_mirror",
    "m350_891227_split_latch_outer_base_and_mirror",
    "m522_lh10_wram_at_c000_fixed_6000_and_hard_mirror",
];

/// Guards that the shared case file still holds exactly the verified W6A set.
#[test]
fn w6a_declares_every_case() {
    let batch = nes2_spec::load_batch(CASES).expect("w6a.json loads");
    assert_eq!(batch.batch, "W6A");
    assert_eq!(batch.names(), W6A_CASES.to_vec());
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
    m264_yoko_register_aliases_scratch_and_both_irq_clocks,
    m264_sub2_removes_6000_read_gate,
    m264_master_fighter_crc_ntsc_pad,
    m264_master_fighter_crc_pal_pad,
    m272_vrc_nibbles_pal_mirroring_and_pa13_irq,
    m274_a13_a14_mode_and_fixed_80_block,
    m274_non_power_of_two_prg_header_selects_lower_mask,
    m280_sub0_menu_protection_and_unrom,
    m280_sub1_menu_protection_and_unrom,
    m280_32_prg_units_never_toggle_reset_mode,
    m283_prg_17_units_6000_rom_and_unsynced_reset,
    m283_prg_32_units_6000_rom_and_unsynced_reset,
    m286_bs5_dip_masks_per_window_and_chr_retention,
    m289_three_prg_modes_chr_write_protect_and_pad,
    m293_three_write_regions_and_four_prg_layouts,
    m294_a8_qualified_outer_latch_and_data_inner_bank,
    m302_ks7057_eight_2k_windows_and_nibbles,
    m303_ks7017_two_phase_banking_delayed_mirror_and_timer,
    m304_smb2j_prg_6000_expansion_reads_and_timer,
    m304_smb2j_chr_ram_configuration,
    m305_ks7031_reversed_2k_prg_and_fds_audio,
    m306_ks7016_decoded_address_and_forced_banks,
    m307_ks7037_split_ram_rom_and_independent_nametables,
    m309_lh51_8k_prg_window_mirror_and_fds_audio,
    m310_k1053_four_prg_modes_and_chr_ram_protection,
    m312_ks7013b_low_prg_high_mirror_and_reset,
    m314_rom_four_registers_cnrom_nrom_and_unrom,
    m314_ram_low_writes_alias_two_registers,
    m319_hp898f_address_registers_chr_latch_and_reset_pad,
    m320_outer_exact_page_and_two_inner_masks,
    m324_farid_conflict_edge_lock_and_partial_reset,
    m326_three_prg_eight_chr_and_per_page_nametables,
    m328_rt01_reproducible_weak_bits_and_boundaries,
    m329_edu2000_four_wram_banks_and_32k_prg,
    m330_three_prg_eight_chr_custom_nt_and_15bit_irq,
    m331_dual_4k_chr_and_two_prg_layouts,
    m332_ws_cnrom_width_lock_and_three_reset_dips,
    m335_ctc09_nrom_width_and_dual_register_lock,
    m337_gamecard_split_latch_all_prg_modes_and_mirror,
    m350_891227_split_latch_outer_base_and_mirror,
    m522_lh10_wram_at_c000_fixed_6000_and_hard_mirror,
}
