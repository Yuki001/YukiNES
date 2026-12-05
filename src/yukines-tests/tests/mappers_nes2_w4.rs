//! NES 2.0 mapper batch `W4` — 33 cases across the 25 VRC2/VRC4 derivative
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

const CASES: &str = "w4.json";

/// Case names in `w4.json`, in file order.
const W4_CASES: [&str; 33] = [
    "m266_address_scramble_external_prg_dac_and_irq",
    "m273_vrc2_decode_and_custom_irq",
    "m298_vrc4_swapped_pins_and_no_repeat_ack",
    "m308_vrc2_and_custom_irq_low_phase",
    "m362_prg32_chr_outer_and_reset",
    "m362_prg64_chr_outer_and_reset",
    "m384_wram_gate_and_data_outer_lock",
    "m398_every_rom_write_updates_outer_address",
    "m447_sub0_outer_modes_dip_lock_wram",
    "m447_sub1_outer_modes_dip_lock_wram",
    "m447_sub2_outer_modes_dip_lock_wram",
    "m448_unrom_uorom_aorom_and_unmapped_wram",
    "m450_microwire_outer_group",
    "m520_chr_zero_bit_three_drives_prg",
    "m524_vrc2_and_custom_bit10_irq",
    "m525_packed_chr_writes_address_aliases",
    "m527_chr_derived_nametable_pages",
    "m529_prg16_and_irq_without_microwire",
    "m529_microwire_93c56",
    "m530_cpu_a3_and_swapped_prg_chr_bits",
    "m542_fixed_6000_rom_and_ciram_overlay",
    "m544_ppu_write_selects_chr_ram_comparator",
    "m559_packed_high_nibbles_extra_prg_and_nametables",
    "m563_sub0_multicart_masks_and_scanline_irq",
    "m563_sub1_multicart_masks_and_scanline_irq",
    "m565_vrc2_swapped_pins_and_custom_112_cycle_period",
    "m570_5000_address_and_chr_outer_masks",
    "m571_sub0_mode_decode_pin_swap_and_reset",
    "m571_sub1_mode_decode_pin_swap_and_reset",
    "m571_sub2_mode_decode_pin_swap_and_reset",
    "m617_sub0_outer_masks_lock_and_or_wired_ports",
    "m617_sub1_outer_masks_lock_and_or_wired_ports",
    "m635_rearranged_rom_regions_dynamic_pins_and_lock",
];

/// Guards that the shared case file still holds exactly the verified W4 set.
#[test]
fn w4_declares_every_case() {
    let batch = nes2_spec::load_batch(CASES).expect("w4.json loads");
    assert_eq!(batch.batch, "W4");
    assert_eq!(batch.names(), W4_CASES.to_vec());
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
    m266_address_scramble_external_prg_dac_and_irq,
    m273_vrc2_decode_and_custom_irq,
    m298_vrc4_swapped_pins_and_no_repeat_ack,
    m308_vrc2_and_custom_irq_low_phase,
    m362_prg32_chr_outer_and_reset,
    m362_prg64_chr_outer_and_reset,
    m384_wram_gate_and_data_outer_lock,
    m398_every_rom_write_updates_outer_address,
    m447_sub0_outer_modes_dip_lock_wram,
    m447_sub1_outer_modes_dip_lock_wram,
    m447_sub2_outer_modes_dip_lock_wram,
    m448_unrom_uorom_aorom_and_unmapped_wram,
    m450_microwire_outer_group,
    m520_chr_zero_bit_three_drives_prg,
    m524_vrc2_and_custom_bit10_irq,
    m525_packed_chr_writes_address_aliases,
    m527_chr_derived_nametable_pages,
    m529_prg16_and_irq_without_microwire,
    m529_microwire_93c56,
    m530_cpu_a3_and_swapped_prg_chr_bits,
    m542_fixed_6000_rom_and_ciram_overlay,
    m544_ppu_write_selects_chr_ram_comparator,
    m559_packed_high_nibbles_extra_prg_and_nametables,
    m563_sub0_multicart_masks_and_scanline_irq,
    m563_sub1_multicart_masks_and_scanline_irq,
    m565_vrc2_swapped_pins_and_custom_112_cycle_period,
    m570_5000_address_and_chr_outer_masks,
    m571_sub0_mode_decode_pin_swap_and_reset,
    m571_sub1_mode_decode_pin_swap_and_reset,
    m571_sub2_mode_decode_pin_swap_and_reset,
    m617_sub0_outer_masks_lock_and_or_wired_ports,
    m617_sub1_outer_masks_lock_and_or_wired_ports,
    m635_rearranged_rom_regions_dynamic_pins_and_lock,
}
