//! NES 2.0 mapper batch `W6B` — 49 cases across the second 32
//! standalone/custom boards (custom/one-off hardware, batch 2/3).
//!
//! The shared executor in `yukines_tests::nes2_spec` replays each declarative
//! case and checks a save-state round trip.
//!
//! One `#[test]` per case keeps `cargo test` parallel-friendly and pins a
//! failure to a single mapper path.

use yukines_tests::nes2_spec;

const CASES: &str = "w6b.json";

/// Case names in `w6b.json`, in file order.
const W6B_CASES: [&str; 49] = [
    "m346_ks7012_exact_addresses_and_wram",
    "m347_ks7030_split_wram_and_displaced_prg_pages",
    "m352_reset_cycles_raw_prg_count_and_chr_together",
    "m352_sub0_ks106c_game_selects_mirroring",
    "m352_sub1_fixed_header_mirroring",
    "m354_sub0_address_modes_chr_protection_and_6000_retention",
    "m354_sub1_address_modes_chr_protection_and_6000_retention",
    "m355_without_pic_rom_passthrough_memory",
    "m355_pic16c54_address_wiring_pattern_1",
    "m355_pic16c54_address_wiring_pattern_2",
    "m355_pic16c54_address_wiring_pattern_3",
    "m357_bitcorp_smb2j_banks_unrom_dip_and_timer",
    "m359_prg_four_masks_chr_wiring_and_dual_irq",
    "m359_chr_ram_bypasses_chr_banking",
    "m360_sub0_reset_counter_and_same_prg_for_dip_0_1",
    "m360_sub1_low_register_and_d5_prg_enable",
    "m368_yung08_mirrored_bank_inputs_latch_and_timer",
    "m375_six_prg_layouts_wram_chr_protect_and_address_lock",
    "m380_sub0_uxrom_nrom_modes_and_pad",
    "m380_sub1_uxrom_nrom_modes_and_pad",
    "m380_sub2_uxrom_nrom_modes_and_pad",
    "m382_outer_lock_bus_conflict_and_retained_inner_bank",
    "m389_three_address_latches_and_64k_unrom",
    "m390_four_prg_modes_dip_or_and_reset_retention",
    "m396_sub0_bank_select_mirror_bits_and_reset",
    "m396_sub1_bank_select_mirror_bits_and_reset",
    "m396_sub2_bank_select_mirror_bits_and_reset",
    "m396_sub3_bank_select_mirror_bits_and_reset",
    "m403_three_defined_registers_and_gated_chr_ram_latch",
    "m413_pcm_serial_wrap_7_cycle_threshold_and_scanline_irq",
    "m414_conflict_chr_modes_and_delayed_reset_pad_gate",
    "m416_smb2j_five_prg_layouts_timer_and_reset_ram_byte",
    "m417_sub0_nametable_wiring_and_cpu_irq",
    "m417_sub1_nametable_wiring_and_cpu_irq",
    "m428_solder_pad_reset_cycle_prg_width_and_four_chr_masks",
    "m431_unrom_split_data_latches_and_mirror_retention",
    "m433_nc20mb_mirror_bit_and_nrom_width",
    "m434_unrom_low_outer_and_conflict_inner",
    "m437_unrom_low_outer_and_conflict_inner",
    "m452_sub0_movably_overlaid_single_and_double_wram",
    "m452_sub1_address_decodes_ram_aliases_and_retained_e000",
    "m463_eight_dip_addresses_and_three_banking_registers",
    "m465_address_to_unrom_data_lock_and_reset",
    "m466_prg_32_units_open_bus_and_retained_inner_latch",
    "m466_prg_64_units_open_bus_and_retained_inner_latch",
    "m470_aorom_outer_data_and_independent_one_screen_pages",
    "m471_address_latch_and_unconditional_scanline_irq",
    "m540_prg_four_masks_chr_wiring_and_dual_irq",
    "m540_chr_ram_bypasses_chr_banking",
];

/// The 32 boards the batch manifest (`docs/nes2-mappers/batches.json`) lists.
const W6B_MAPPERS: [u16; 32] = [
    346, 347, 352, 354, 355, 357, 359, 360, 368, 375, 380, 382, 389, 390, 396, 403, 413, 414, 416,
    417, 428, 431, 433, 434, 437, 452, 463, 465, 466, 470, 471, 540,
];

/// Guards that the shared case file still holds exactly the verified W6B set
/// and that every board of the manifest has at least one case.
#[test]
fn w6b_declares_every_case() {
    let batch = nes2_spec::load_batch(CASES).expect("w6b.json loads");
    assert_eq!(batch.batch, "W6B");
    assert_eq!(batch.names(), W6B_CASES.to_vec());
    for mapper in W6B_MAPPERS {
        assert!(
            batch.cases.iter().any(|case| case.mapper == mapper),
            "mapper {mapper} has no case in w6b.json"
        );
    }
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
    m346_ks7012_exact_addresses_and_wram,
    m347_ks7030_split_wram_and_displaced_prg_pages,
    m352_reset_cycles_raw_prg_count_and_chr_together,
    m352_sub0_ks106c_game_selects_mirroring,
    m352_sub1_fixed_header_mirroring,
    m354_sub0_address_modes_chr_protection_and_6000_retention,
    m354_sub1_address_modes_chr_protection_and_6000_retention,
    m355_without_pic_rom_passthrough_memory,
    m355_pic16c54_address_wiring_pattern_1,
    m355_pic16c54_address_wiring_pattern_2,
    m355_pic16c54_address_wiring_pattern_3,
    m357_bitcorp_smb2j_banks_unrom_dip_and_timer,
    m359_prg_four_masks_chr_wiring_and_dual_irq,
    m359_chr_ram_bypasses_chr_banking,
    m360_sub0_reset_counter_and_same_prg_for_dip_0_1,
    m360_sub1_low_register_and_d5_prg_enable,
    m368_yung08_mirrored_bank_inputs_latch_and_timer,
    m375_six_prg_layouts_wram_chr_protect_and_address_lock,
    m380_sub0_uxrom_nrom_modes_and_pad,
    m380_sub1_uxrom_nrom_modes_and_pad,
    m380_sub2_uxrom_nrom_modes_and_pad,
    m382_outer_lock_bus_conflict_and_retained_inner_bank,
    m389_three_address_latches_and_64k_unrom,
    m390_four_prg_modes_dip_or_and_reset_retention,
    m396_sub0_bank_select_mirror_bits_and_reset,
    m396_sub1_bank_select_mirror_bits_and_reset,
    m396_sub2_bank_select_mirror_bits_and_reset,
    m396_sub3_bank_select_mirror_bits_and_reset,
    m403_three_defined_registers_and_gated_chr_ram_latch,
    m413_pcm_serial_wrap_7_cycle_threshold_and_scanline_irq,
    m414_conflict_chr_modes_and_delayed_reset_pad_gate,
    m416_smb2j_five_prg_layouts_timer_and_reset_ram_byte,
    m417_sub0_nametable_wiring_and_cpu_irq,
    m417_sub1_nametable_wiring_and_cpu_irq,
    m428_solder_pad_reset_cycle_prg_width_and_four_chr_masks,
    m431_unrom_split_data_latches_and_mirror_retention,
    m433_nc20mb_mirror_bit_and_nrom_width,
    m434_unrom_low_outer_and_conflict_inner,
    m437_unrom_low_outer_and_conflict_inner,
    m452_sub0_movably_overlaid_single_and_double_wram,
    m452_sub1_address_decodes_ram_aliases_and_retained_e000,
    m463_eight_dip_addresses_and_three_banking_registers,
    m465_address_to_unrom_data_lock_and_reset,
    m466_prg_32_units_open_bus_and_retained_inner_latch,
    m466_prg_64_units_open_bus_and_retained_inner_latch,
    m470_aorom_outer_data_and_independent_one_screen_pages,
    m471_address_latch_and_unconditional_scanline_irq,
    m540_prg_four_masks_chr_wiring_and_dual_irq,
    m540_chr_ram_bypasses_chr_banking,
}
