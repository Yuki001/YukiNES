//! NES 2.0 mapper batch `W2` — 21 cases.
//!
//! Every case is the exact declarative case that passes on the real
//! declarative mapper test suite,
//! replayed through the shared executor in `yukines_tests::nes2_spec`, plus a
//! save-state round trip at the end of each case.
//!
//! One `#[test]` per case keeps `cargo test` parallel-friendly and pins a
//! failure to a single mapper path.

use yukines_tests::nes2_spec;

const CASES: &str = "w2.json";

/// Case names in `w2.json`, in file order.
const W2_CASES: [&str; 21] = [
    "m281_board_outer_prg_chr_and_nametable_masks",
    "m281_all_prg_widths_reversal_and_wram",
    "m281_all_chr_widths_and_mmc4_tiles",
    "m281_ciram_and_chr_rom_nametables",
    "m281_alu_dip_and_soft_reset_retention",
    "m281_chr_ram_write_enable",
    "m281_irq_cpu_clock_directions_masks_xor_hold",
    "m281_irq_ppu_a12_ppu_reads_and_cpu_writes",
    "m282_board_outer_prg_chr_and_nametable_masks",
    "m295_board_outer_prg_chr_and_nametable_masks",
    "m356_tc3294_register_cycle_lock_and_chr_nametables",
    "m358_board_outer_prg_chr_and_nametable_masks",
    "m386_board_outer_prg_chr_and_nametable_masks",
    "m387_board_outer_prg_chr_and_nametable_masks",
    "m388_board_outer_prg_chr_and_nametable_masks",
    "m394_sub0_mmc3_nrom_and_jy_switch",
    "m394_sub1_mmc3_nrom_and_jy_switch",
    "m397_board_outer_prg_chr_and_nametable_masks",
    "m418_n118_index_prg_and_chr_register_mirroring",
    "m421_board_outer_prg_chr_and_nametable_masks",
    "m557_n118_index_prg_and_chr_register_mirroring",
];

/// Guards that the shared case file still holds exactly the verified W2 set.
#[test]
fn w2_declares_every_case() {
    let batch = nes2_spec::load_batch(CASES).expect("w2.json loads");
    assert_eq!(batch.batch, "W2");
    assert_eq!(batch.names(), W2_CASES.to_vec());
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
    m281_board_outer_prg_chr_and_nametable_masks,
    m281_all_prg_widths_reversal_and_wram,
    m281_all_chr_widths_and_mmc4_tiles,
    m281_ciram_and_chr_rom_nametables,
    m281_alu_dip_and_soft_reset_retention,
    m281_chr_ram_write_enable,
    m281_irq_cpu_clock_directions_masks_xor_hold,
    m281_irq_ppu_a12_ppu_reads_and_cpu_writes,
    m282_board_outer_prg_chr_and_nametable_masks,
    m295_board_outer_prg_chr_and_nametable_masks,
    m356_tc3294_register_cycle_lock_and_chr_nametables,
    m358_board_outer_prg_chr_and_nametable_masks,
    m386_board_outer_prg_chr_and_nametable_masks,
    m387_board_outer_prg_chr_and_nametable_masks,
    m388_board_outer_prg_chr_and_nametable_masks,
    m394_sub0_mmc3_nrom_and_jy_switch,
    m394_sub1_mmc3_nrom_and_jy_switch,
    m397_board_outer_prg_chr_and_nametable_masks,
    m418_n118_index_prg_and_chr_register_mirroring,
    m421_board_outer_prg_chr_and_nametable_masks,
    m557_n118_index_prg_and_chr_register_mirroring,
}
