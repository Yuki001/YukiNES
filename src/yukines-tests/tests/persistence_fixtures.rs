//! Save-state and battery persistence compatibility fixtures.
//!
//! Fixtures in `rust/yukines-tests/fixtures/` verify:
//! whole-machine save states in every historical layout (v5..v13) and battery
//! `.sav` payloads straight out of the reference `Cartridge.SaveBattery()`.
//! Each state fixture carries a manifest entry with the sha-256 of the bytes,
//! the SHA-256 of the re-serialized v13 state and the current Rust renderer's
//! framebuffer signature after replaying 30 frames from the loaded state.
//!
//! These tests are the automated form of `module-and-mapper-map.md` §5.3:
//! the Rust reader must accept every historical layout, reconstruct exactly the
//! state the reference reconstructs, and re-serialize byte-identically.

use yukines_core::rom::sha256::Sha256;
use yukines_core::rom::Cartridge;
use yukines_core::Emulator;
use yukines_tests::synthetic_rom::{self, Spec};
use yukines_tests::testrom_path;
use std::path::{Path, PathBuf};

fn fixtures_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures")
}

struct Row {
    name: String,
    version: i32,
    rom: String,
    sha256: String,
    resaved_sha256: String,
    replay_fnv: u16,
}

fn manifest() -> Vec<Row> {
    let text = std::fs::read_to_string(fixtures_dir().join("manifest.tsv")).expect("manifest.tsv");
    text.lines()
        .skip(1)
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            let f: Vec<&str> = line.split('\t').collect();
            assert!(f.len() >= 8, "bad manifest row: {line}");
            Row {
                name: f[0].to_string(),
                version: f[1].parse().expect("version"),
                rom: f[2].to_string(),
                sha256: f[4].to_string(),
                resaved_sha256: f[6].to_string(),
                replay_fnv: f[7].parse().expect("replay_fnv"),
            }
        })
        .collect()
}

fn sha256_hex(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    hasher
        .finish()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Fixture signature: FNV-1a over the framebuffer bytes,
/// folded to 16 bits.
fn framebuffer_fnv(fb: &[u32]) -> u16 {
    let mut hash: u32 = 2_166_136_261;
    for px in fb {
        for byte in px.to_le_bytes() {
            hash ^= u32::from(byte);
            hash = hash.wrapping_mul(16_777_619);
        }
    }
    let folded = hash ^ (hash >> 16);
    (folded & 0xFFFF) as u16
}

#[test]
fn state_fixtures_load_replay_and_resave_identically() {
    let rows = manifest();
    assert_eq!(18, rows.len(), "v5..v13 for two ROMs");

    for row in &rows {
        let state_path = fixtures_dir().join(format!("{}.v{}.state", row.name, row.version));
        let state = std::fs::read(&state_path).expect("state fixture");
        assert_eq!(
            row.sha256,
            sha256_hex(&state),
            "{} fixture bytes drifted",
            state_path.display()
        );

        // The manifest stores repo-relative paths; `testrom_path` roots at testroms/.
        let rom = testrom_path(row.rom.trim_start_matches("testroms/"));
        let mut emu = Emulator::new();
        // The reference fixtures used standard pads, including on ROMs that
        // now auto-select a peripheral from the NES 2.0 database.
        emu.config.port2_device = "NesController".into();
        emu.load_rom(&rom.to_string_lossy()).expect("load rom");
        emu.load_state(&state)
            .unwrap_or_else(|e| panic!("{}.v{} rejected: {e}", row.name, row.version));

        // Deterministic replay from the restored state must match the recorded fixture.
        for _ in 0..30 {
            emu.step_frame();
        }
        assert_eq!(
            row.replay_fnv,
            framebuffer_fnv(emu.framebuffer()),
            "{}.v{} replays differently",
            row.name,
            row.version
        );

        // Re-serialising produces exactly what the reference reader produced.
        let resaved = emu.save_state().expect("save state");
        assert_eq!(
            row.resaved_sha256,
            sha256_hex(&resaved),
            "{}.v{} does not re-save to the C# v13 bytes",
            row.name,
            row.version
        );
        let resaved_fixture =
            std::fs::read(fixtures_dir().join(format!("{}.v{}.resaved.state", row.name, row.version)))
                .expect("resaved fixture");
        assert_eq!(resaved_fixture, resaved, "{}.v{} resave mismatch", row.name, row.version);
    }
}

fn battery_cart(mapper: u16) -> Cartridge {
    let data = synthetic_rom::build(Spec {
        mapper,
        prg_banks16k: 2,
        chr_banks8k: 1,
        battery: true,
        ..Spec::default()
    });
    let mut emu = Emulator::new();
    emu.load_rom_from_bytes(&data, "battery.nes").expect("synthetic battery rom");
    emu.machine.take().unwrap().bus.cart
}

#[test]
fn battery_fixtures_round_trip() {
    // 1) Pre-magic raw WRAM image: loads as a bare mirror.
    let bare = std::fs::read(fixtures_dir().join("battery-bare-wram.sav")).expect("bare sav");
    assert_eq!(8192, bare.len());
    let mut cart = battery_cart(4);
    cart.load_battery_bytes(&bare).expect("raw wram load");
    assert_eq!(bare, cart.data.wram[..8192], "raw WRAM mirror");
    // Re-saving upgrades it to the magic block format.
    let resaved = cart.battery_bytes();
    assert_eq!(&0x4E53_5631u32.to_le_bytes(), &resaved[..4]);

    // 2) Magic multi-block battery file: byte round-trip.
    let blocks = std::fs::read(fixtures_dir().join("battery-blocks.sav")).expect("blocks sav");
    let mut cart = battery_cart(4);
    cart.load_battery_bytes(&blocks).expect("block load");
    assert_eq!(blocks, cart.battery_bytes(), "block format round-trip");

    // 3) Datach: 512-byte EEPROM block including the non-zero reserved area.
    let datach = std::fs::read(fixtures_dir().join("battery-datach-512.sav")).expect("datach sav");
    let mut cart = battery_cart(157);
    cart.load_battery_bytes(&datach).expect("datach load");
    let saved_blocks = cart.mapper.get_battery_blocks();
    assert_eq!(1, saved_blocks.len());
    assert_eq!(512, saved_blocks[0].len());
    assert_eq!(0x40, saved_blocks[0][0], "24C01 area");
    assert_eq!(0x80, saved_blocks[0][128], "reserved area must survive");
    assert_eq!(0xC0, saved_blocks[0][256], "24C02 area");
    assert_eq!(datach, cart.battery_bytes(), "Datach 512-byte round-trip");
}
