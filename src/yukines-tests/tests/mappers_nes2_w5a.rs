//! NES 2.0 mapper batch `W5A` — 65 cases across the first 36 MMC3-derivative
//! boards.
//!
//! Every case is the exact declarative case that passes on the real
//! declarative mapper test suite,
//! replayed through the shared executor in `yukines_tests::nes2_spec`, plus a
//! save-state round trip at the end of each case.
//!
//! One `#[test]` per case keeps `cargo test` parallel-friendly and pins a
//! failure to a single mapper path.

use yukines_tests::nes2_spec;

const CASES: &str = "w5a.json";

/// Case names in `w5a.json`, in file order.
const W5A_CASES: [&str; 65] = [
    "m258_sub0_outer_modes_and_permutations",
    "m258_sub1_outer_modes_and_permutations",
    "m259_a001_gate_and_prg_override",
    "m260_custom_chr_mirroring_outer_lock_and_dip",
    "m262_per_quadrant_chr_and_ram_override",
    "m263_data_permutation_and_exact_address_aliases",
    "m267_split_outer_bits_and_d7_lock",
    "m268_sub0_outer_gnrom_lock_and_register_ports",
    "m268_sub1_outer_gnrom_lock_and_register_ports",
    "m268_sub2_outer_gnrom_lock_and_register_ports",
    "m268_sub3_outer_gnrom_lock_and_register_ports",
    "m268_sub4_outer_gnrom_lock_and_register_ports",
    "m268_sub5_outer_gnrom_lock_and_register_ports",
    "m268_sub6_outer_gnrom_lock_and_register_ports",
    "m268_sub7_outer_gnrom_lock_and_register_ports",
    "m268_sub8_outer_gnrom_lock_and_register_ports",
    "m268_sub9_outer_gnrom_lock_and_register_ports",
    "m268_sub10_outer_gnrom_lock_and_register_ports",
    "m268_sub11_outer_gnrom_lock_and_register_ports",
    "m268_mixed_chr_rom_ram_comparator",
    "m268_sub8_chr_ram_protect_and_extra_latch",
    "m268_sub9_chr_ram_protect_and_extra_latch",
    "m269_prg_derived_chr_serial_index_and_lock",
    "m287_address_banks_and_reset_changes_mode_condition",
    "m291_chr_outer_and_prg32_override",
    "m292_even_protection_reads_sample_cpu_ram",
    "m313_sub0_four_reset_groups",
    "m313_sub1_four_reset_groups",
    "m313_sub2_four_reset_groups",
    "m313_sub3_four_reset_groups",
    "m313_sub4_four_reset_groups",
    "m315_6800_decoder_and_paired_prg_windows",
    "m321_ax5202p_prg_override_and_write_gate",
    "m322_split_address_bits_and_four_bank_modes",
    "m325_mali_address_and_bank_bit_swaps",
    "m327_sub0_outer_wram_gate_mixed_chr_and_mirror",
    "m327_sub1_outer_wram_gate_mixed_chr_and_mirror",
    "m333_sub0_a12_register_and_reset_retention",
    "m333_sub1_a12_register_and_reset_retention",
    "m334_address_gate_partial_bus_dip_and_reset",
    "m339_sub0_width_decoder_and_read_pad",
    "m339_sub1_width_decoder_and_read_pad",
    "m339_sub2_width_decoder_and_read_pad",
    "m339_sub3_width_decoder_and_read_pad",
    "m339_sub4_width_decoder_and_read_pad",
    "m342_outer_prg_chr_sram_modes_and_lock",
    "m342_mmc3_personality_flags",
    "m344_wram_control_and_reset_pad_open_bus",
    "m345_chr8_shared_latch_and_outer_mirroring",
    "m348_6800_decoder_and_paired_prg_windows",
    "m351_three_cores_and_nrom_prg_chr_overlay",
    "m353_four_pal_modes_mixed_chr_mirroring_and_fds",
    "m361_ax5202p_outer_and_wram_gate",
    "m361_kick_master_patch_changes_irq_scanline",
    "m364_width_masks_and_retained_outer_on_reset",
    "m366_ax5202p_outer_and_wram_gate",
    "m367_sub0_dip_changes_prg_wiring",
    "m367_sub1_dip_changes_prg_wiring",
    "m369_nrom_mmc3_and_mapper40_with_two_irq_sources",
    "m370_ppu_chr_mirroring_masks_and_menu_dip",
    "m373_split_prg_and_wrapped_outer_registers",
    "m373_eight_kib_chr_bypasses_outer_mask",
    "m392_nrom_ram_to_locked_mmc3_rom",
    "m472_outer_readback_and_reset_only_bit7",
    "m555_timer_status_and_mixed_chr_ram",
];

/// Guards that the shared case file still holds exactly the verified W5A set.
#[test]
fn w5a_declares_every_case() {
    let batch = nes2_spec::load_batch(CASES).expect("w5a.json loads");
    assert_eq!(batch.batch, "W5A");
    assert_eq!(batch.names(), W5A_CASES.to_vec());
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
    m258_sub0_outer_modes_and_permutations,
    m258_sub1_outer_modes_and_permutations,
    m259_a001_gate_and_prg_override,
    m260_custom_chr_mirroring_outer_lock_and_dip,
    m262_per_quadrant_chr_and_ram_override,
    m263_data_permutation_and_exact_address_aliases,
    m267_split_outer_bits_and_d7_lock,
    m268_sub0_outer_gnrom_lock_and_register_ports,
    m268_sub1_outer_gnrom_lock_and_register_ports,
    m268_sub2_outer_gnrom_lock_and_register_ports,
    m268_sub3_outer_gnrom_lock_and_register_ports,
    m268_sub4_outer_gnrom_lock_and_register_ports,
    m268_sub5_outer_gnrom_lock_and_register_ports,
    m268_sub6_outer_gnrom_lock_and_register_ports,
    m268_sub7_outer_gnrom_lock_and_register_ports,
    m268_sub8_outer_gnrom_lock_and_register_ports,
    m268_sub9_outer_gnrom_lock_and_register_ports,
    m268_sub10_outer_gnrom_lock_and_register_ports,
    m268_sub11_outer_gnrom_lock_and_register_ports,
    m268_mixed_chr_rom_ram_comparator,
    m268_sub8_chr_ram_protect_and_extra_latch,
    m268_sub9_chr_ram_protect_and_extra_latch,
    m269_prg_derived_chr_serial_index_and_lock,
    m287_address_banks_and_reset_changes_mode_condition,
    m291_chr_outer_and_prg32_override,
    m292_even_protection_reads_sample_cpu_ram,
    m313_sub0_four_reset_groups,
    m313_sub1_four_reset_groups,
    m313_sub2_four_reset_groups,
    m313_sub3_four_reset_groups,
    m313_sub4_four_reset_groups,
    m315_6800_decoder_and_paired_prg_windows,
    m321_ax5202p_prg_override_and_write_gate,
    m322_split_address_bits_and_four_bank_modes,
    m325_mali_address_and_bank_bit_swaps,
    m327_sub0_outer_wram_gate_mixed_chr_and_mirror,
    m327_sub1_outer_wram_gate_mixed_chr_and_mirror,
    m333_sub0_a12_register_and_reset_retention,
    m333_sub1_a12_register_and_reset_retention,
    m334_address_gate_partial_bus_dip_and_reset,
    m339_sub0_width_decoder_and_read_pad,
    m339_sub1_width_decoder_and_read_pad,
    m339_sub2_width_decoder_and_read_pad,
    m339_sub3_width_decoder_and_read_pad,
    m339_sub4_width_decoder_and_read_pad,
    m342_outer_prg_chr_sram_modes_and_lock,
    m342_mmc3_personality_flags,
    m344_wram_control_and_reset_pad_open_bus,
    m345_chr8_shared_latch_and_outer_mirroring,
    m348_6800_decoder_and_paired_prg_windows,
    m351_three_cores_and_nrom_prg_chr_overlay,
    m353_four_pal_modes_mixed_chr_mirroring_and_fds,
    m361_ax5202p_outer_and_wram_gate,
    m361_kick_master_patch_changes_irq_scanline,
    m364_width_masks_and_retained_outer_on_reset,
    m366_ax5202p_outer_and_wram_gate,
    m367_sub0_dip_changes_prg_wiring,
    m367_sub1_dip_changes_prg_wiring,
    m369_nrom_mmc3_and_mapper40_with_two_irq_sources,
    m370_ppu_chr_mirroring_masks_and_menu_dip,
    m373_split_prg_and_wrapped_outer_registers,
    m373_eight_kib_chr_bypasses_outer_mask,
    m392_nrom_ram_to_locked_mmc3_rom,
    m472_outer_readback_and_reset_only_bit7,
    m555_timer_status_and_mixed_chr_ram,
}
