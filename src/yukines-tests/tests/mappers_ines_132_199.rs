//! Classic iNES mapper batch `INES_132_199` — 63 mappers.
//!
//! Declarative mapper test cases; intentional
//! reference differences are documented in the corresponding JSON descriptions.
//! Each case also checks the shared executor's automatic save-state round trip.

use yukines_tests::nes2_spec;

const CASES: &str = "ines_132_199.json";

/// Added or renamed JSON cases must update the declarations below.
#[test]
fn ines_132_199_declares_every_case() {
    let batch = nes2_spec::load_batch(CASES).expect("ines_132_199.json loads");
    assert_eq!(batch.batch, "INES_132_199");
    assert_eq!(batch.names(), INES_132_199_CASES.to_vec());
}

/// Case names in file order.
const INES_132_199_CASES: [&str; 92] = [
    "m132_txc_command_protection",
    "m133_sachen_latch_decode",
    "m134_outer_modes_lock_dip_reset",
    "m136_txc_command_protection",
    "m137_s8259_registers_and_nametables",
    "m138_s8259_registers_and_nametables",
    "m139_s8259_registers_and_nametables",
    "m140_data_latch_banking",
    "m141_s8259_registers_and_nametables",
    "m142_ks7032_prg6000_nibble_irq",
    "m143_tca01_address_protection",
    "m144_data_latch_banking",
    "m145_sachen_latch_decode",
    "m146_sachen_latch_decode",
    "m147_txc_command_protection",
    "m148_sachen_latch_decode",
    "m149_sachen_latch_decode",
    "m150_s74ls374n_register_readback_and_reset_dip",
    "m151_three_prg_two_chr_registers",
    "m152_data_latch_banking",
    "m153_bandai_banks_mirror_irq",
    "m154_namco118_banks_single_screen",
    "m155_mmc1a_serial_prg_chr_mirror_wram",
    "m156_chr_16bit_registers_and_mirror",
    "m157_bandai_banks_mirror_irq",
    "m157_serial_eeprom_write_read",
    "m158_rambo_banks_ciram_and_cpu_irq",
    "m158_punes_prg_rotation_reference_gap",
    "m159_bandai_banks_mirror_irq",
    "m159_serial_eeprom_write_read",
    "m160_sachen_latch_decode",
    "m162_waixing_prg_protection_reset",
    "m162_waixing_scanline_chr_halves",
    "m163_waixing_prg_protection_reset",
    "m163_waixing_scanline_chr_halves",
    "m163_one_mib_register2_swap_exception",
    "m164_pec9588_prg_modes_eeprom_and_wram",
    "m165_fd_fe_chr_latches_and_ram",
    "m166_subor_xor_prg_modes",
    "m167_subor_xor_prg_modes",
    "m167_mirror_and_wram_reference_gap",
    "m168_racermate_prg_banks",
    "m168_racermate_chr_protection_and_irq_yukines",
    "m170_protection_d6_to_d7",
    "m171_kaiser_even_odd_chr_banks",
    "m172_txc_command_protection",
    "m173_txc_command_protection",
    "m174_address_latch_nrom_modes_reset",
    "m175_delayed_prg_commit_on_reset_vector",
    "m176_fk23c_sub0_modes_chr_wram_irq",
    "m176_fk23c_sub1_modes_chr_wram_irq",
    "m176_fk23c_sub2_modes_chr_wram_irq",
    "m176_fk23c_sub3_modes_chr_wram_irq",
    "m176_fk23c_sub4_modes_chr_wram_irq",
    "m176_fk23c_sub5_modes_chr_wram_irq",
    "m176_fk23c_dip_decode_and_reset_cycle",
    "m176_jx9003b_high_prg_chr_registers",
    "m176_gamestar_hst_outer_prg",
    "m176_fk_cnrom_mask_and_ignored_mmc3_alias",
    "m176_fs005_expansion_ram_banks_and_swapped_indexes",
    "m177_prg_mirror_reset_and_wram",
    "m178_education_prg_modes_wram_sound_reset",
    "m178_sub3_reset_pad_address_lines",
    "m180_data_latch_banking",
    "m181_protected_chr_enable_keys",
    "m182_scrambled_ports_outer_modes_and_irq",
    "m183_vrc4_prg6000_address_latch_chr_mirrors",
    "m183_disconnected_irq_reference_gap",
    "m184_data_latch_banking",
    "m185_protected_chr_enable_keys",
    "m187_exp_prg_modes_and_protection",
    "m188_karaoke_prg_modes_extdev",
    "m188_zero_latch_size_reference_gap",
    "m189_low_port_prg_chr_irq",
    "m190_googoo_prg_chr_wram",
    "m191_mmc3_prg_mixed_chr_ram_irq",
    "m191_sub1_fixed_prg_and_chr_outer",
    "m192_mmc3_prg_mixed_chr_ram_irq",
    "m193_ntdec_low_registers",
    "m194_mmc3_prg_mixed_chr_ram_irq",
    "m195_mmc3_prg_mixed_chr_ram_irq",
    "m195_dynamic_chr_detection_cpu_ppudata",
    "m195_expansion_wram_reference_gap",
    "m196_scrambled_mmc3_ports",
    "m196_legacy_6000_nrom_mode_yukines",
    "m197_sub0_chr_layout",
    "m197_sub1_chr_layout",
    "m197_sub2_chr_layout",
    "m197_sub3_chr_layout",
    "m197_sub3_reset_inner_register_reference_gap",
    "m198_prg_remap_dual_wram_chr_irq",
    "m199_unbanked_chr_ram_dual_wram_prg_a19",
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
    m132_txc_command_protection,
    m133_sachen_latch_decode,
    m134_outer_modes_lock_dip_reset,
    m136_txc_command_protection,
    m137_s8259_registers_and_nametables,
    m138_s8259_registers_and_nametables,
    m139_s8259_registers_and_nametables,
    m140_data_latch_banking,
    m141_s8259_registers_and_nametables,
    m142_ks7032_prg6000_nibble_irq,
    m143_tca01_address_protection,
    m144_data_latch_banking,
    m145_sachen_latch_decode,
    m146_sachen_latch_decode,
    m147_txc_command_protection,
    m148_sachen_latch_decode,
    m149_sachen_latch_decode,
    m150_s74ls374n_register_readback_and_reset_dip,
    m151_three_prg_two_chr_registers,
    m152_data_latch_banking,
    m153_bandai_banks_mirror_irq,
    m154_namco118_banks_single_screen,
    m155_mmc1a_serial_prg_chr_mirror_wram,
    m156_chr_16bit_registers_and_mirror,
    m157_bandai_banks_mirror_irq,
    m157_serial_eeprom_write_read,
    m158_rambo_banks_ciram_and_cpu_irq,
    m158_punes_prg_rotation_reference_gap,
    m159_bandai_banks_mirror_irq,
    m159_serial_eeprom_write_read,
    m160_sachen_latch_decode,
    m162_waixing_prg_protection_reset,
    m162_waixing_scanline_chr_halves,
    m163_waixing_prg_protection_reset,
    m163_waixing_scanline_chr_halves,
    m163_one_mib_register2_swap_exception,
    m164_pec9588_prg_modes_eeprom_and_wram,
    m165_fd_fe_chr_latches_and_ram,
    m166_subor_xor_prg_modes,
    m167_subor_xor_prg_modes,
    m167_mirror_and_wram_reference_gap,
    m168_racermate_prg_banks,
    m168_racermate_chr_protection_and_irq_yukines,
    m170_protection_d6_to_d7,
    m171_kaiser_even_odd_chr_banks,
    m172_txc_command_protection,
    m173_txc_command_protection,
    m174_address_latch_nrom_modes_reset,
    m175_delayed_prg_commit_on_reset_vector,
    m176_fk23c_sub0_modes_chr_wram_irq,
    m176_fk23c_sub1_modes_chr_wram_irq,
    m176_fk23c_sub2_modes_chr_wram_irq,
    m176_fk23c_sub3_modes_chr_wram_irq,
    m176_fk23c_sub4_modes_chr_wram_irq,
    m176_fk23c_sub5_modes_chr_wram_irq,
    m176_fk23c_dip_decode_and_reset_cycle,
    m176_jx9003b_high_prg_chr_registers,
    m176_gamestar_hst_outer_prg,
    m176_fk_cnrom_mask_and_ignored_mmc3_alias,
    m176_fs005_expansion_ram_banks_and_swapped_indexes,
    m177_prg_mirror_reset_and_wram,
    m178_education_prg_modes_wram_sound_reset,
    m178_sub3_reset_pad_address_lines,
    m180_data_latch_banking,
    m181_protected_chr_enable_keys,
    m182_scrambled_ports_outer_modes_and_irq,
    m183_vrc4_prg6000_address_latch_chr_mirrors,
    m183_disconnected_irq_reference_gap,
    m184_data_latch_banking,
    m185_protected_chr_enable_keys,
    m187_exp_prg_modes_and_protection,
    m188_zero_latch_size_reference_gap,
    m189_low_port_prg_chr_irq,
    m190_googoo_prg_chr_wram,
    m191_mmc3_prg_mixed_chr_ram_irq,
    m191_sub1_fixed_prg_and_chr_outer,
    m192_mmc3_prg_mixed_chr_ram_irq,
    m193_ntdec_low_registers,
    m194_mmc3_prg_mixed_chr_ram_irq,
    m195_mmc3_prg_mixed_chr_ram_irq,
    m195_dynamic_chr_detection_cpu_ppudata,
    m195_expansion_wram_reference_gap,
    m196_scrambled_mmc3_ports,
    m196_legacy_6000_nrom_mode_yukines,
    m197_sub0_chr_layout,
    m197_sub1_chr_layout,
    m197_sub2_chr_layout,
    m197_sub3_chr_layout,
    m197_sub3_reset_inner_register_reference_gap,
    m198_prg_remap_dual_wram_chr_irq,
    m199_unbanked_chr_ram_dual_wram_prg_a19,
}

#[test]
fn m188_karaoke_prg_modes_extdev() {
    let batch = nes2_spec::load_batch(CASES).unwrap();
    let mut case = batch.case("m188_karaoke_prg_modes_extdev").unwrap().clone();
    // D3–D7 remain on the bus while the microphone drives D0–D2.
    case.override_cpu_read(0x6000, 0x3B);
    case.override_cpu_read(0x7FFF, 0x3B);
    nes2_spec::run_case(&case).unwrap();
}

