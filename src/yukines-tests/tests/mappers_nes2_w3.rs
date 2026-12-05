//! NES 2.0 mapper batch `W3` — 14 cases.
//!
//! Every case is the exact declarative case that passes on the real
//! declarative mapper test suite,
//! replayed through the shared executor in `yukines_tests::nes2_spec`, plus a
//! save-state round trip at the end of each case.
//!
//! One `#[test]` per case keeps `cargo test` parallel-friendly and pins a
//! failure to a single mapper path.

use yukines_tests::nes2_spec;

const CASES: &str = "w3.json";

/// Case names in `w3.json`, in file order.
const W3_CASES: [&str; 14] = [
    "m297_mapper70_mmc1_switch_and_register_retention",
    "m323_outer_lock_and_wram_enable_gate",
    "m374_four_reset_groups_and_serial_banks",
    "m404_outer_mask_lock_and_legacy_serial_reset",
    "m461_address_extension_and_chr_masks",
    "m483_seven_game_reset_cycle",
    "m498_nrom_width_or_and_mmc1_outer",
    "m499_address_lock_and_consecutive_write_filter",
    "m543_serial_outer_bank_and_all_wram_banks",
    "m546_address_decode_modes_chr_protection_and_wram",
    "m550_address_latch_lock_in_both_modes",
    "m621_parallel_low_port_and_mmc1a_prg_bit",
    "m637_override_prg_modes_dip_and_reset",
    "m638_address_prg_and_mmc1_chr_inner_bits",
];

/// Guards that the shared case file still holds exactly the verified W3 set.
#[test]
fn w3_declares_every_case() {
    let batch = nes2_spec::load_batch(CASES).expect("w3.json loads");
    assert_eq!(batch.batch, "W3");
    assert_eq!(batch.names(), W3_CASES.to_vec());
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
    m297_mapper70_mmc1_switch_and_register_retention,
    m323_outer_lock_and_wram_enable_gate,
    m374_four_reset_groups_and_serial_banks,
    m404_outer_mask_lock_and_legacy_serial_reset,
    m461_address_extension_and_chr_masks,
    m483_seven_game_reset_cycle,
    m498_nrom_width_or_and_mmc1_outer,
    m499_address_lock_and_consecutive_write_filter,
    m543_serial_outer_bank_and_all_wram_banks,
    m546_address_decode_modes_chr_protection_and_wram,
    m550_address_latch_lock_in_both_modes,
    m621_parallel_low_port_and_mmc1a_prg_bit,
    m637_override_prg_modes_dip_and_reset,
    m638_address_prg_and_mmc1_chr_inner_bits,
}
