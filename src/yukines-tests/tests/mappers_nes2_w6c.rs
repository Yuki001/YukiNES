//! NES 2.0 mapper batch `W6C` — 40 cases across the third 32
//! standalone/custom boards.
//!
//! The shared executor in `yukines_tests::nes2_spec` replays each declarative
//! case and checks a save-state round trip.
//!
//! One `#[test]` per case keeps `cargo test` parallel-friendly and pins a
//! failure to a single mapper path.

use yukines_tests::nes2_spec;

const CASES: &str = "w6c.json";

/// Case names in `w6c.json`, in file order.
const W6C_CASES: [&str; 40] = [
    "m476_four_expansion_registers_and_karaoke_pad",
    "m486_ks7009_direct_dxrom_registers_and_full_width",
    "m487_sub0_nina_and_color_dreams_modes",
    "m487_sub1_nina_and_color_dreams_modes",
    "m493_ave_two_ranges_and_reset_ram_byte",
    "m495_dual_ppu_latches_and_chr_selected_mirroring",
    "m518_subor_ports_and_nametable_latched_background_chr",
    "m519_eh8813a_lock_chr_inner_and_hardware_pad_cycle",
    "m519_eh8813a_scratch_nibbles_and_aliases",
    "m521_dreamtech_exact_5020_and_fixed_upper",
    "m526_bj56_direct_windows_ram_and_free_running_irq",
    "m528_address_game_select_and_vrc_irq_modes",
    "m533_sachen_conflict_and_split_protection_read",
    "m535_lh53_mixed_prg_wram_and_7561_cycle_irq",
    "m539_kid_icarus_sparse_ram_decode_and_mirror_mask",
    "m548_address_latch_commit_periodic_irq_and_fds_audio",
    "m551_hardwired_mirror_chr_rom_and_pcm_ready",
    "m552_x1_017_prg_bit_reversal_chr_swap_and_wram",
    "m553_sachen_constant_low_prg_and_upper_16k",
    "m554_ks7010_banks_on_rom_reads_including_reset_vector",
    "m558_bit_swap_prg_overrides_and_scanline_chr",
    "m558_93cxx_serial_eeprom_prg_64_units",
    "m558_93cxx_serial_eeprom_prg_128_units",
    "m558_93c66_write_all_reaches_last_byte",
    "m558_two_kib_ram_with_serial_storage",
    "m561_bung_1m_modes_4m_prg_dram_and_two_irqs",
    "m561_bung_sub3_prg_expansion_and_misc_trainer",
    "m562_venus_2m_4m_chr_ports_last_access_and_irq",
    "m562_venus_sub6_8k_layout_and_ram_trainer",
    "m582_four_prg_registers_and_ff_reset_values",
    "m584_expansion_a8_and_prg_chr_register_split",
    "m587_outer_lock_unrom_nrom_and_four_mirrors",
    "m588_e_and_f_decode_and_6000_window",
    "m595_serial_prg_latch_sst_id_program_and_sector_erase",
    "m598_data_bit_register_select_and_four_mirrors",
    "m605_nrom_and_64k_128k_unrom_data_split",
    "m609_repeated_8k_16k_and_32k_prg_slots",
    "m614_new_star_mode_field_and_address_outer_bit",
    "m615_lb12in1_two_unrom_widths_and_nrom",
    "m640_scratch_aliases_and_split_prg_write_decode",
];

/// The 32 boards the batch manifest (`docs/nes2-mappers/batches.json`) lists.
const W6C_MAPPERS: [u16; 32] = [
    476, 486, 487, 493, 495, 518, 519, 521, 526, 528, 533, 535, 539, 548, 551, 552, 553, 554, 558, 561, 562, 582, 584, 587, 588, 595, 598, 605, 609, 614, 615, 640,
];

/// Guards that the shared case file still holds exactly the verified W6C set
/// and that every board of the manifest has at least one case.
#[test]
fn w6c_declares_every_case() {
    let batch = nes2_spec::load_batch(CASES).expect("w6c.json loads");
    assert_eq!(batch.batch, "W6C");
    assert_eq!(batch.names(), W6C_CASES.to_vec());
    for mapper in W6C_MAPPERS {
        assert!(
            batch.cases.iter().any(|case| case.mapper == mapper),
            "mapper {mapper} has no case in w6c.json"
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
    m476_four_expansion_registers_and_karaoke_pad,
    m486_ks7009_direct_dxrom_registers_and_full_width,
    m487_sub0_nina_and_color_dreams_modes,
    m487_sub1_nina_and_color_dreams_modes,
    m493_ave_two_ranges_and_reset_ram_byte,
    m495_dual_ppu_latches_and_chr_selected_mirroring,
    m518_subor_ports_and_nametable_latched_background_chr,
    m519_eh8813a_lock_chr_inner_and_hardware_pad_cycle,
    m519_eh8813a_scratch_nibbles_and_aliases,
    m521_dreamtech_exact_5020_and_fixed_upper,
    m526_bj56_direct_windows_ram_and_free_running_irq,
    m528_address_game_select_and_vrc_irq_modes,
    m533_sachen_conflict_and_split_protection_read,
    m535_lh53_mixed_prg_wram_and_7561_cycle_irq,
    m539_kid_icarus_sparse_ram_decode_and_mirror_mask,
    m548_address_latch_commit_periodic_irq_and_fds_audio,
    m551_hardwired_mirror_chr_rom_and_pcm_ready,
    m552_x1_017_prg_bit_reversal_chr_swap_and_wram,
    m553_sachen_constant_low_prg_and_upper_16k,
    m554_ks7010_banks_on_rom_reads_including_reset_vector,
    m558_bit_swap_prg_overrides_and_scanline_chr,
    m558_93cxx_serial_eeprom_prg_64_units,
    m558_93cxx_serial_eeprom_prg_128_units,
    m558_93c66_write_all_reaches_last_byte,
    m558_two_kib_ram_with_serial_storage,
    m561_bung_1m_modes_4m_prg_dram_and_two_irqs,
    m561_bung_sub3_prg_expansion_and_misc_trainer,
    m562_venus_2m_4m_chr_ports_last_access_and_irq,
    m562_venus_sub6_8k_layout_and_ram_trainer,
    m582_four_prg_registers_and_ff_reset_values,
    m584_expansion_a8_and_prg_chr_register_split,
    m587_outer_lock_unrom_nrom_and_four_mirrors,
    m588_e_and_f_decode_and_6000_window,
    m595_serial_prg_latch_sst_id_program_and_sector_erase,
    m598_data_bit_register_select_and_four_mirrors,
    m605_nrom_and_64k_128k_unrom_data_split,
    m609_repeated_8k_16k_and_32k_prg_slots,
    m614_new_star_mode_field_and_address_outer_bit,
    m615_lb12in1_two_unrom_widths_and_nrom,
    m640_scratch_aliases_and_split_prg_write_decode,
}
