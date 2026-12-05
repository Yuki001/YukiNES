//! NES 2.0 mapper batch `W7` — the four OneBus VTxx `SoC` boards
//! (`256`, `270`, `408`, `436`).
//!
//! Every case is the exact declarative case that passes on the real
//! declarative mapper test suite,
//! replayed through the shared executor in `yukines_tests::nes2_spec`, plus a
//! save-state round trip at the end of each case.
//!
//! One `#[test]` per case keeps `cargo test` parallel-friendly and pins a
//! failure to a single mapper path.

use yukines_tests::nes2_spec;

const CASES: &str = "w7.json";

/// Case names in `w7.json`, in file order.
const W7_CASES: [&str; 33] = [
    "m256_sub0_prg_chr_ppudata_power_and_reset",
    "m256_sub0_chr_rom_ppudata_power_and_reset",
    "m256_sub2_prg_chr_ppudata_power_and_reset",
    "m256_sub2_chr_rom_ppudata_power_and_reset",
    "m256_native_registers_prg_chr_masks_and_mmc3_gate",
    "m256_extended_apu_pcm_dma_and_two_dip_ports",
    "m256_sub1_direct_and_mmc3_register_permutations",
    "m256_sub2_direct_and_mmc3_register_permutations",
    "m256_sub3_direct_and_mmc3_register_permutations",
    "m256_sub4_direct_and_mmc3_register_permutations",
    "m256_sub5_direct_and_mmc3_register_permutations",
    "m256_sub10_opcode_transform_runtime_config_and_reset",
    "m256_sub11_opcode_transform_runtime_config_and_reset",
    "m256_sub12_opcode_transform_runtime_config_and_reset",
    "m256_sub13_opcode_transform_runtime_config_and_reset",
    "m256_sub14_opcode_transform_runtime_config_and_reset",
    "m256_sub15_opcode_transform_runtime_config_and_reset",
    "m270_sub0_prg_chr_ppudata_power_and_reset",
    "m270_sub0_chr_rom_ppudata_power_and_reset",
    "m270_sub0_412c_outer_bits_and_4242_chr_ram_overlay",
    "m270_sub1_412c_outer_bits_and_4242_chr_ram_overlay",
    "m270_sub2_412c_outer_bits_and_4242_chr_ram_overlay",
    "m270_sub3_412c_outer_bits_and_4242_chr_ram_overlay",
    "m408_sub0_prg_chr_ppudata_power_and_reset",
    "m408_sub0_chr_rom_ppudata_power_and_reset",
    "m408_native_mmc3_unrom_mmc1_and_chr_ram",
    "m408_sub12_4139_alt_outer_bits",
    "m408_sub14_4139_alt_outer_bits",
    "m408_misc_security_serial_command_and_410f_outer_bank",
    "m436_sub0_prg_chr_ppudata_power_and_reset",
    "m436_sub0_chr_rom_ppudata_power_and_reset",
    "m436_sub0_split_prg_chr_outer_selection_and_defaults",
    "m436_sub1_411c_outer_gate_and_identity_ports",
];

/// The four boards the batch manifest (`docs/nes2-mappers/batches.json`) lists.
const W7_MAPPERS: [u16; 4] = [256, 270, 408, 436];

/// Guards that the shared case file still holds exactly the verified W7 set and
/// that every board of the manifest has at least one case.
#[test]
fn w7_declares_every_case() {
    let batch = nes2_spec::load_batch(CASES).expect("w7.json loads");
    assert_eq!(batch.batch, "W7");
    assert_eq!(batch.names(), W7_CASES.to_vec());
    for mapper in W7_MAPPERS {
        assert!(
            batch.cases.iter().any(|case| case.mapper == mapper),
            "mapper {mapper} has no case in w7.json"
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
    m256_sub0_prg_chr_ppudata_power_and_reset,
    m256_sub0_chr_rom_ppudata_power_and_reset,
    m256_sub2_prg_chr_ppudata_power_and_reset,
    m256_sub2_chr_rom_ppudata_power_and_reset,
    m256_native_registers_prg_chr_masks_and_mmc3_gate,
    m256_extended_apu_pcm_dma_and_two_dip_ports,
    m256_sub1_direct_and_mmc3_register_permutations,
    m256_sub2_direct_and_mmc3_register_permutations,
    m256_sub3_direct_and_mmc3_register_permutations,
    m256_sub4_direct_and_mmc3_register_permutations,
    m256_sub5_direct_and_mmc3_register_permutations,
    m256_sub10_opcode_transform_runtime_config_and_reset,
    m256_sub11_opcode_transform_runtime_config_and_reset,
    m256_sub12_opcode_transform_runtime_config_and_reset,
    m256_sub13_opcode_transform_runtime_config_and_reset,
    m256_sub14_opcode_transform_runtime_config_and_reset,
    m256_sub15_opcode_transform_runtime_config_and_reset,
    m270_sub0_prg_chr_ppudata_power_and_reset,
    m270_sub0_chr_rom_ppudata_power_and_reset,
    m270_sub0_412c_outer_bits_and_4242_chr_ram_overlay,
    m270_sub1_412c_outer_bits_and_4242_chr_ram_overlay,
    m270_sub2_412c_outer_bits_and_4242_chr_ram_overlay,
    m270_sub3_412c_outer_bits_and_4242_chr_ram_overlay,
    m408_sub0_prg_chr_ppudata_power_and_reset,
    m408_sub0_chr_rom_ppudata_power_and_reset,
    m408_native_mmc3_unrom_mmc1_and_chr_ram,
    m408_sub12_4139_alt_outer_bits,
    m408_sub14_4139_alt_outer_bits,
    m408_misc_security_serial_command_and_410f_outer_bank,
    m436_sub0_prg_chr_ppudata_power_and_reset,
    m436_sub0_chr_rom_ppudata_power_and_reset,
    m436_sub0_split_prg_chr_outer_selection_and_defaults,
    m436_sub1_411c_outer_gate_and_identity_ports,
}
