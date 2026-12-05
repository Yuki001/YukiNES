//! NES 2.0 mapper batch `W5C` — 43 cases across the last 35 MMC3-derivative
//! boards (MMC3 family, batch 3/3).
//!
//! Every case is the exact declarative case that passes on the real
//! declarative mapper test suite,
//! replayed through the shared executor in `yukines_tests::nes2_spec`, plus a
//! save-state round trip at the end of each case.
//!
//! One `#[test]` per case keeps `cargo test` parallel-friendly and pins a
//! failure to a single mapper path.

use yukines_tests::nes2_spec;

const CASES: &str = "w5c.json";

/// Case names in `w5c.json`, in file order.
const W5C_CASES: [&str; 43] = [
    "m484_data_lock_and_legacy_wram",
    "m490_nrom_and_d0_pad_read",
    "m503_nrom_and_two_bit_reset_pad",
    "m504_address_masks_and_nrom128_override",
    "m505_xor_address_nrom_mmc3_and_pad",
    "m506_address_permutation_and_inner_widths",
    "m507_data_widths_and_reset_pad_xor",
    "m508_three_prg_modes_fixed_chr_and_pad",
    "m509_address_modes_lock_and_wram_side_effect",
    "m510_first_nonzero_lock_and_split_outer_bits",
    "m511_sub0_prg_overrides_and_dip",
    "m511_sub1_prg_overrides_and_dip",
    "m512_extra_nametables_chr_ram_and_wram",
    "m513_sa9602b_chr_latch_and_fixed_last_banks",
    "m516_a4_outer_decode_and_high_write_override",
    "m523_jncota_chr_pairs_prg_modes_and_hardwired_mirror",
    "m523_vertical_header_mirror_is_fixed",
    "m536_even_odd_registers_and_fixed_chr",
    "m537_odd_prg_outer_bit_and_chr_a18",
    "m545_fxxx_outer_decode_and_prg_bit_4_redirect",
    "m556_sequential_lock_vrc4_pin_swap_and_dual_irq",
    "m556_unlocked_register_sequence_wraps_in_mmc3_mode",
    "m566_outer_masks_and_chr_controlled_one_screen",
    "m567_sharp_wram_gate_nrom_and_double_chr",
    "m568_sub0_nrom_and_dip_bus",
    "m568_sub1_nrom_and_dip_bus",
    "m569_three_chr_widths_and_32k_prg_override",
    "m572_address_lock_and_high_outer_bits",
    "m572_kick_master_signature_tracks_visible_prg",
    "m578_a1_high_write_mux_and_mask_pair",
    "m594_prg_at_6000_split_chr_and_register_decode",
    "m594_adpcm_fifo_half_full_rate_and_reset",
    "m596_data_lock_independent_of_wram_protect",
    "m597_sharp_gate_prg_overrides_chr_width_and_pad",
    "m613_reset_selects_mmc1_mmc3_and_outer_bank",
    "m616_sharp_outer_gate_and_chr_rom_ram_roundtrip",
    "m618_sub0_prg_and_doubled_chr_wiring",
    "m618_sub1_prg_and_doubled_chr_wiring",
    "m618_sub2_address_modes_and_one_screen",
    "m620_expansion_a8_and_nrom_selector",
    "m629_soft_reset_toggles_nrom_with_outer_bits_retained",
    "m630_sharp_gate_nrom_pair_overrides",
    "m631_three_chr_widths_and_data_outer_bits",
];

/// Guards that the shared case file still holds exactly the verified W5C set.
#[test]
fn w5c_declares_every_case() {
    let batch = nes2_spec::load_batch(CASES).expect("w5c.json loads");
    assert_eq!(batch.batch, "W5C");
    assert_eq!(batch.names(), W5C_CASES.to_vec());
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
    m484_data_lock_and_legacy_wram,
    m490_nrom_and_d0_pad_read,
    m503_nrom_and_two_bit_reset_pad,
    m504_address_masks_and_nrom128_override,
    m505_xor_address_nrom_mmc3_and_pad,
    m506_address_permutation_and_inner_widths,
    m507_data_widths_and_reset_pad_xor,
    m508_three_prg_modes_fixed_chr_and_pad,
    m509_address_modes_lock_and_wram_side_effect,
    m510_first_nonzero_lock_and_split_outer_bits,
    m511_sub0_prg_overrides_and_dip,
    m511_sub1_prg_overrides_and_dip,
    m512_extra_nametables_chr_ram_and_wram,
    m513_sa9602b_chr_latch_and_fixed_last_banks,
    m516_a4_outer_decode_and_high_write_override,
    m523_jncota_chr_pairs_prg_modes_and_hardwired_mirror,
    m523_vertical_header_mirror_is_fixed,
    m536_even_odd_registers_and_fixed_chr,
    m537_odd_prg_outer_bit_and_chr_a18,
    m545_fxxx_outer_decode_and_prg_bit_4_redirect,
    m556_sequential_lock_vrc4_pin_swap_and_dual_irq,
    m556_unlocked_register_sequence_wraps_in_mmc3_mode,
    m566_outer_masks_and_chr_controlled_one_screen,
    m567_sharp_wram_gate_nrom_and_double_chr,
    m568_sub0_nrom_and_dip_bus,
    m568_sub1_nrom_and_dip_bus,
    m569_three_chr_widths_and_32k_prg_override,
    m572_address_lock_and_high_outer_bits,
    m572_kick_master_signature_tracks_visible_prg,
    m578_a1_high_write_mux_and_mask_pair,
    m594_prg_at_6000_split_chr_and_register_decode,
    m594_adpcm_fifo_half_full_rate_and_reset,
    m596_data_lock_independent_of_wram_protect,
    m597_sharp_gate_prg_overrides_chr_width_and_pad,
    m613_reset_selects_mmc1_mmc3_and_outer_bank,
    m616_sharp_outer_gate_and_chr_rom_ram_roundtrip,
    m618_sub0_prg_and_doubled_chr_wiring,
    m618_sub1_prg_and_doubled_chr_wiring,
    m618_sub2_address_modes_and_one_screen,
    m620_expansion_a8_and_nrom_selector,
    m629_soft_reset_toggles_nrom_with_outer_bits_retained,
    m630_sharp_gate_nrom_pair_overrides,
    m631_three_chr_widths_and_data_outer_bits,
}
