//! UNIF board batch — all 213 supported UNIF boards plus the three YukiNES
//! aliases (`MMC3`, `AMROM`, `AOROM`).
//!
//! The shared executor in `yukines_tests::nes2_spec` synthesizes a UNIF image
//! for each declarative case, replays the steps and checks a save-state round trip.
//!
//! Two guards keep the table honest:
//!
//! * [`unif_suite_declares_every_case`] — the case file and the `#[test]`s in
//!   this file stay in sync.
//! * [`unif_board_table_covers_every_reference_board`] — every board name in
//!   `cases/unif-boards.json` parses through `unif::parse` **and**
//!   instantiates a mapper through `create_mapper`.

use std::path::{Path, PathBuf};

use yukines_core::mappers::registry::create_mapper;
use yukines_core::rom::unif;
use yukines_tests::nes2_spec;

const CASES: &str = "unif_boards.json";

/// Case names in `unif_boards.json`, in file order.
const UNIF_CASES: [&str; 25] = [
    "unif_le05_bios_mirror_and_chr_latch",
    "unif_pec586_512k_overlay_protection_and_wram",
    "unif_pec586_lookup_table_prg",
    "unif_sss_nrom_256_expansion_ram_status_and_watchdog",
    "unif_t2271_outer_modes_lock_reset_nibble_and_irq",
    "unif_transformer_keyboard_poll_irq_and_wram",
    "unif_81_01_31_c_mmc3_outer_chr_ram_and_tks_mirroring",
    "unif_resetnrom_xin1_split_prg_and_reset_cycle",
    "unif_ks106c_split_prg_and_reset_cycle",
    "unif_ks106c_game_selects_mirroring",
    "unif_kg256_latches_prg_chr_mirroring_and_reset",
    "unif_k3088_three_outer_bits_and_no_reset_mode_select",
    "unif_streetfigter_power_outer_bank_and_partial_port",
    "unif_8237a_outer_prg_and_protection",
    "unif_coolboy_register_port_and_256k_chr_ram",
    "unif_mindkids_register_port_and_256k_chr_ram",
    "unif_tr1rom_force_four_screen",
    "unif_cprom_16k_chr_ram",
    "unif_unrom512_32k_chr_ram_and_battery_latch",
    "unif_fk23c_256k_chr_ram_and_dip_gate",
    "unif_fs005_four_wram_banks_and_mixed_chr",
    "unif_sa9602b_32k_chr_ram_and_prg_outer_latch",
    "unif_dance_onebus_native_registers_and_reset",
    "unif_tkrom_battery_wram_and_mmc3",
    "unif_slrom_mmc1_serial_prg_chr_and_mirroring",
];

/// Guards that the shared case file still holds the verified UNIF set and that
/// every case has a `#[test]` of the same name in this file.
#[test]
fn unif_suite_declares_every_case() {
    let batch = nes2_spec::load_batch(CASES).expect("unif_boards.json loads");
    assert_eq!(batch.batch, "UNIF");
    assert_eq!(batch.names(), UNIF_CASES.to_vec());
    let source = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/mappers_unif.rs"),
    )
    .expect("own test source");
    for name in UNIF_CASES {
        assert!(
            source.contains(&format!("    {name},")),
            "unif_boards.json case {name} has no #[test]"
        );
    }
}

/// One deterministic UNIF image for a board name (32 KiB PRG / 8 KiB CHR).
pub(super) fn unif_image(board: &str) -> Vec<u8> {
    let mut data = vec![0u8; 32];
    data[..4].copy_from_slice(b"UNIF");
    let mut name = board.as_bytes().to_vec();
    if !name.contains(&0) {
        name.push(0);
    }
    for (id, payload) in [
        (*b"MAPR", name.as_slice()),
        (*b"MIRR", &[0u8][..]),
        (*b"PRG0", &[0u8; 32768][..]),
        (*b"CHR0", &[0u8; 8192][..]),
    ] {
        data.extend_from_slice(&id);
        data.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        data.extend_from_slice(payload);
    }
    data
}

fn inventory_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("cases/unif-boards.json")
}

/// Every board name of the reference inventory parses and builds a mapper.
#[test]
fn unif_board_table_covers_every_reference_board() {
    let text = std::fs::read_to_string(inventory_path()).expect("unif-boards.json");
    let root = nes2_spec::parse_json(&text).expect("unif-boards.json parses");
    let mut names: Vec<String> = Vec::new();
    for key in ["mapped", "unif_only"] {
        let entries = root
            .get(key)
            .and_then(|value| value.as_array())
            .unwrap_or_else(|| panic!("unif-boards.json has no {key} array"));
        for entry in entries {
            let name = entry
                .get("name")
                .and_then(|value| value.as_str())
                .unwrap_or_else(|| panic!("{key} entry without a name"));
            names.push(name.to_string());
        }
    }
    let alias = root
        .get("legacy_yukines_aliases")
        .and_then(|value| value.as_array())
        .expect("legacy_yukines_aliases");
    for entry in alias {
        names.push(
            entry
                .as_str()
                .expect("legacy alias must be a string")
                .to_string(),
        );
    }
    assert_eq!(names.len(), 216, "inventory holds 213 boards + 3 aliases");
    assert_eq!(
        unif::BOARDS.len(),
        250,
        "board table holds the base inventory, 3 aliases and 34 additional boards"
    );

    for name in &names {
        let image = unif_image(name);
        let parsed = unif::parse(&image, "board.unf")
            .unwrap_or_else(|error| panic!("board {name} does not parse: {error}"));
        let mut cart = parsed.into_cart_data();
        create_mapper(&mut cart)
            .unwrap_or_else(|error| panic!("board {name} has no mapper: {error}"));
    }
}

/// Every name of the board table is reachable through `unif::parse`, including
/// the license-prefixed spellings used by real dumps.
#[test]
fn unif_board_names_match_case_insensitively_with_prefixes() {
    let inventory = std::fs::read_to_string(inventory_path()).expect("unif-boards.json");
    let root = nes2_spec::parse_json(&inventory).expect("unif-boards.json parses");
    for key in ["mapped", "unif_only"] {
        let entries = root
            .get(key)
            .and_then(|value| value.as_array())
            .unwrap_or_else(|| panic!("unif-boards.json has no {key} array"));
        for entry in entries {
            let name = entry
                .get("name")
                .and_then(|value| value.as_str())
                .unwrap_or_else(|| panic!("{key} entry without a name"));
            for spelled in [
                name.to_string(),
                format!("NES-{name}"),
                format!("BMC-{name}"),
                name.to_lowercase(),
            ] {
                let image = unif_image(&spelled);
                unif::parse(&image, "board.unf")
                    .unwrap_or_else(|error| panic!("board {spelled} does not parse: {error}"));
            }
        }
    }
}

/// Unknown boards still fail loudly.
#[test]
fn unif_unknown_board_is_rejected() {
    let image = unif_image("SOMETHING-WEIRD");
    let error = unif::parse(&image, "board.unf").expect_err("unknown board must fail");
    assert!(error.to_string().contains("not supported"));
}

macro_rules! unif_cases {
    ($( $name:ident ),* $(,)?) => {
        $(
            #[test]
            fn $name() {
                nes2_spec::assert_case_passes(CASES, stringify!($name));
            }
        )*
    };
}

unif_cases! {
    unif_le05_bios_mirror_and_chr_latch,
    unif_pec586_512k_overlay_protection_and_wram,
    unif_pec586_lookup_table_prg,
    unif_sss_nrom_256_expansion_ram_status_and_watchdog,
    unif_t2271_outer_modes_lock_reset_nibble_and_irq,
    unif_transformer_keyboard_poll_irq_and_wram,
    unif_81_01_31_c_mmc3_outer_chr_ram_and_tks_mirroring,
    unif_resetnrom_xin1_split_prg_and_reset_cycle,
    unif_ks106c_split_prg_and_reset_cycle,
    unif_ks106c_game_selects_mirroring,
    unif_kg256_latches_prg_chr_mirroring_and_reset,
    unif_k3088_three_outer_bits_and_no_reset_mode_select,
    unif_streetfigter_power_outer_bank_and_partial_port,
    unif_8237a_outer_prg_and_protection,
    unif_coolboy_register_port_and_256k_chr_ram,
    unif_mindkids_register_port_and_256k_chr_ram,
    unif_tr1rom_force_four_screen,
    unif_cprom_16k_chr_ram,
    unif_unrom512_32k_chr_ram_and_battery_latch,
    unif_fk23c_256k_chr_ram_and_dip_gate,
    unif_fs005_four_wram_banks_and_mixed_chr,
    unif_sa9602b_32k_chr_ram_and_prg_outer_latch,
    unif_dance_onebus_native_registers_and_reset,
    unif_tkrom_battery_wram_and_mmc3,
    unif_slrom_mmc1_serial_prg_chr_and_mirroring,
}
