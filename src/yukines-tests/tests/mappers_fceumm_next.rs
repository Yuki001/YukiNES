//! Shared declarative cases plus rendering/audio probes.
//! Every JSON case runs with the executor's fresh-machine save-state round trip.
//! Expected behavior follows the agreed hardware semantics, including DripGame
//! WRAM gating/attribute bank polarity and PEC-286's fixed upper PRG bank.

use yukines_core::audio::AudioChannel;
use yukines_core::bus::Bus;
use yukines_core::mappers::{PpuBusCtx, registry::create_mapper};
use yukines_core::rom::{CartData, Cartridge, unif};
use yukines_core::{Emulator, Machine};
use yukines_tests::nes2_spec;

const CASES: &str = "fceumm_next_mappers.json";

macro_rules! mapper_cases {
    ($( $name:ident ),* $(,)?) => {
        const CASE_NAMES: &[&str] = &[$(stringify!($name)),*];
        $(
            #[test]
            fn $name() {
                nes2_spec::assert_case_passes(CASES, stringify!($name));
            }
        )*
    };
}

mapper_cases! {
    m248_mmc3_outer_prg_chr_and_reset,
    m248_rendered_hblank_irq,
    m257_128k_complete_bank_lookup,
    m257_512k_sparse_overlay_and_modes,
    m257_protection_lut_and_open_bus,
    m284_prg_chr_wram_mirroring_and_jumper,
    m284_cpu_irq_latch_ack_and_one_shot,
    m284_two_sound_fifo_status_and_reset,
    m371_spanish_prg_modes_mirror_and_ram,
    m440_prg_address_data_reversal_and_ram,
    m440_extra_toggle_and_protection_lut,
    m442_golden_key_bank_bits_and_reset,
    m515_latch_ranges_internal_rom_adc_and_opll_io,
    m547_prg_wram_windows_chr_ram_and_mirroring,
    m547_jis_lookup_all_pages_and_invalid_codes,
    m547_irq_upcounter_reload_and_ack,
    unif_next_dripgame,
    unif_next_konami_qtai,
    unif_next_820310_c,
    unif_next_k_3032,
    unif_next_m2c52a,
    unif_next_golden_16in1_spc001,
    unif_next_k_3010,
    unif_next_k_3071,
    unif_next_dg574b,
    unif_next_tl_8042,
    unif_next_gn_23,
    unif_next_k_3102,
    unif_next_971107_00g,
    unif_next_k_3011,
    unif_next_k_3011_25,
}

#[test]
fn fceumm_next_suite_declares_every_case_and_builds_every_rom() {
    let batch = nes2_spec::load_batch(CASES).expect("fceumm_next_mappers.json loads");
    assert_eq!(batch.batch, "FCEUMM_NEXT");
    assert_eq!(batch.names(), CASE_NAMES);

    // Validate synthetic image fields independently of mapper availability.
    let root = nes2_spec::parse_json(include_str!(
        "../cases/fceumm_next_mappers.json"
    ))
    .expect("strict JSON");
    for case in root.get("cases").and_then(|v| v.as_array()).unwrap() {
        let name = case.get("name").and_then(|v| v.as_str()).unwrap();
        nes2_spec::synthesize_rom(case.get("rom").unwrap())
            .unwrap_or_else(|error| panic!("{name}: {error}"));
    }
}

fn emulator(mapper: u16, prg_16k: usize, chr_8k: usize) -> Emulator {
    let spec = format!(
        r#"{{"mapper":{mapper},"prg_16k":{prg_16k},"chr_8k":{chr_8k},"prg_ram_kb":16,"chr_ram_kb":8}}"#
    );
    let rom = nes2_spec::synthesize_rom(&nes2_spec::parse_json(&spec).unwrap()).unwrap();
    let mut emu = Emulator::new();
    emu.config.load_battery_from_disk = false;
    emu.config.auto_save_battery = false;
    emu.load_rom_from_bytes(&rom, "fceumm-next-probe.nes")
        .expect("mapper ROM loads");
    emu
}

fn write_ppu(bus: &mut Bus, address: u16, value: u8) {
    bus.cpu_write(0x2006, (address >> 8) as u8, 0);
    bus.cpu_write(0x2006, address as u8, 0);
    bus.ppu.commit_pending_v();
    bus.cpu_write(0x2007, value, 0);
}

#[test]
fn m248_irq_clocks_only_visible_rendered_dot_260() {
    let mut emu = emulator(248, 32, 8);
    let bus = emu.bus_mut();
    // Standard MMC3 A12 split: BG at $0000, sprites at $1000 -> A12 rises at dot 260.
    bus.cpu_write(0x2000, 0x08, 0);
    bus.cpu_write(0xc000, 0, 0);
    bus.cpu_write(0xc001, 0, 0);
    bus.cpu_write(0xe001, 0, 0);

    // Forced blank must not clock the IRQ.
    for _ in 0..341 {
        bus.tick_ppu();
    }
    assert!(!bus.cart.irq_line());

    // Enable rendering; non-visible scanlines 240, 241 must not clock the IRQ.
    bus.cpu_write(0x2001, 0x18, 0);
    for scanline in [240, 241] {
        bus.ppu.scanline = scanline;
        bus.ppu.dot = 0;
        for _ in 0..341 {
            bus.tick_ppu();
        }
        assert!(!bus.cart.irq_line(), "non-visible scanline {scanline}");
    }

    // Visible scanline: A12 stays low through dot 260 (dummy AT read), then
    // rises on dot 261 when the first $1000 sprite pattern fetch begins.
    bus.ppu.scanline = 10;
    bus.ppu.dot = 0;
    for _ in 0..260 {
        bus.tick_ppu();
    }
    assert!(!bus.cart.irq_line());
    bus.tick_ppu();
    assert!(bus.cart.irq_line());

    bus.cpu_write(0xe000, 0, 0);
    assert!(!bus.cart.irq_line());
}

#[test]
fn pec586_background_fetch_flag_follows_register_zero_bit_seven() {
    for (mapper, prg) in [(257, 8), (257, 32), (371, 64), (440, 8), (442, 128)] {
        let mut emu = emulator(mapper, prg, 0);
        assert!(!emu.cart().mapper.pec586_bg_fetch(), "mapper {mapper}");
        for (address, value, expected) in [
            (0x5000, 0x80, true),
            (0x5100, 0, true),
            (0x5800, 0x7f, false),
            (0x58ff, 0xff, true),
            (0x5000, 0, false),
        ] {
            emu.bus_mut().cpu_write(address, value, 0);
            assert_eq!(
                emu.cart().mapper.pec586_bg_fetch(),
                expected,
                "mapper {mapper}, register {address:04X} = {value:02X}"
            );
        }
    }
}

#[test]
fn m284_dripsound_both_channels_clock_mix_and_restore_fifo() {
    let gains = [1.0; AudioChannel::COUNT];
    for channel in 0..2 {
        let mut emu = emulator(284, 16, 4);
        let base = 0x8000 + channel * 4;
        assert!(emu.cart().mapper.wants_audio_clock());
        assert_eq!(emu.cart().mix_expansion_audio(&gains), 0.0);
        for (offset, value) in [(0, 0), (2, 4), (3, 0xf0), (1, 0xe0), (1, 0xa0)] {
            emu.bus_mut().cpu_write(base + offset, value, 0);
        }
        assert_eq!(emu.bus_mut().cpu_read(0x5000 + channel * 0x800, 0), 0);
        assert_eq!(emu.bus_mut().cpu_read(0x5800 - channel * 0x800, 0), 0x40);
        let state = emu.save_state().expect("FIFO saves");
        let mut restored = emulator(284, 16, 4);
        restored.load_state(&state).expect("FIFO restores");
        let mut heard = false;
        for _ in 0..64 {
            emu.cart_mut().audio_clock(Machine::Ntsc);
            restored.cart_mut().audio_clock(Machine::Ntsc);
            let sample = emu.cart().mix_expansion_audio(&gains);
            assert!(sample.is_finite());
            heard |= sample.abs() > f32::EPSILON;
            assert_eq!(sample, restored.cart().mix_expansion_audio(&gains));
        }
        assert!(heard, "DripSound channel {channel} must produce audio");
        assert_eq!(emu.bus_mut().cpu_read(0x5000 + channel * 0x800, 0), 0x40);
    }
}

#[test]
fn m284_rendering_attribute_fetch_uses_last_tile_and_hardware_mirroring() {
    let mut emu = emulator(284, 16, 4);
    let bus = emu.bus_mut();
    let ctx = PpuBusCtx {
        bg_fetch: true,
        render_enabled: true,
        ..PpuBusCtx::default()
    };
    for mode in 0..4 {
        bus.cpu_write(0x800a, 4 | mode, 0);
        for table in 0..4 {
            let nt = table * 0x400;
            let bank = match mode {
                0 => table & 1,  // Vertical: A10.
                1 => table >> 1, // Horizontal: A11.
                2 => 0,
                _ => 1,
            };
            for palette in 0..4 {
                // Distinct entries at adjacent tile offsets catch indexing by
                // the attribute address rather than the preceding tile fetch.
                bus.cpu_write(0xc021, palette | 0xfc, 0);
                bus.cpu_write(0xc421, (palette ^ 3) | 0xfc, 0);
                bus.cpu_write(0xc022, 1, 0);
                bus.cpu_write(0xc422, 2, 0);
                bus.cart.read_nt(nt + 0x21, &ctx);
                let expected = if bank == 0 { palette } else { palette ^ 3 };
                assert_eq!(bus.cart.read_nt(nt + 0x3c0, &ctx), expected * 0x55);
                // A repeated attribute fetch must retain the last tile index.
                assert_eq!(bus.cart.read_nt(nt + 0x3ff, &ctx), expected * 0x55);
                bus.cart.read_nt(nt + 0x22, &ctx);
                assert_eq!(
                    bus.cart.read_nt(nt + 0x3c0, &ctx),
                    if bank == 0 { 0x55 } else { 0xaa }
                );
            }
        }
    }
    bus.cpu_write(0x800a, 0, 0);
    bus.cart.write_nt(0x3c0, 0x1b);
    bus.cart.read_nt(0x21, &ctx);
    assert_eq!(bus.cart.read_nt(0x3c0, &ctx), 0x1b);
}

#[test]
fn m284_ppu_pipeline_renders_extended_attribute_palette() {
    for (control, color) in [(0, 0x11), (4, 0x21)] {
        let mut emu = emulator(284, 16, 4);
        let bus = emu.bus_mut();
        // Tile zero: opaque plane 0, transparent plane 1.
        bus.cart.data.chr[..8].fill(0xff);
        bus.cart.data.chr[8..16].fill(0);
        for offset in 0..0x3c0 {
            bus.cart.write_nt(offset, 0);
            bus.cpu_write(0xc000 + offset, 2, 0);
        }
        bus.cart.write_nt(0x3c0, 0);
        write_ppu(bus, 0x3f01, 0x11);
        write_ppu(bus, 0x3f09, 0x21);
        bus.cpu_write(0x800a, control, 0);
        bus.cpu_write(0x2000, 0, 0);
        bus.cpu_write(0x2005, 0, 0);
        bus.cpu_write(0x2005, 0, 0);
        // Reset the VRAM address after palette writes, then render real fetches.
        bus.cpu_write(0x2006, 0x20, 0);
        bus.cpu_write(0x2006, 0, 0);
        bus.ppu.commit_pending_v();
        bus.ppu.scanline = 0;
        bus.ppu.dot = 0;
        bus.cpu_write(0x2001, 0x0a, 0);
        for _ in 0..341 * 3 {
            bus.tick_ppu();
        }
        assert_eq!(
            bus.ppu.framebuffer[256 + 64],
            bus.ppu.palette.lookup(color, 0)
        );
    }
}

#[test]
fn m515_ym2413_note_on_produces_expansion_audio() {
    let mut emu = emulator(515, 128, 0);
    let gains = [1.0; AudioChannel::COUNT];
    assert!(emu.cart().mapper.wants_audio_clock());
    // YM2413 preset instrument 1, loudest volume, F-number and key-on/block.
    for (register, value) in [(0x30, 0x10), (0x10, 0x80), (0x20, 0x15)] {
        emu.bus_mut().cpu_write(0x6000, register, 0);
        emu.bus_mut().cpu_write(0x6001, value, 0);
    }
    let mut peak = 0.0f32;
    for _ in 0..100_000 {
        emu.cart_mut().audio_clock(Machine::Ntsc);
        let sample = emu.cart().mix_expansion_audio(&gains);
        assert!(sample.is_finite());
        peak = peak.max(sample.abs());
    }
    assert!(peak > f32::EPSILON, "YM2413 key-on must be audible");
    assert_eq!(
        emu.cart().mix_expansion_audio(&[0.0; AudioChannel::COUNT]),
        0.0
    );
}

fn qtai_bus(chr_size: usize) -> (Bus, Vec<u8>) {
    let font: Vec<u8> = (0..chr_size)
        .map(|i| (i as u8).wrapping_mul(13) ^ (i >> 8) as u8 ^ (i >> 16) as u8)
        .collect();
    let mut data = CartData {
        mapper_number: 547,
        nes2: true,
        prg: vec![0; 640 * 1024],
        chr: font.clone(),
        chr_rom_size: chr_size,
        chr_ram_size: 8192,
        prg_ram_size: 16384,
        wram: vec![0; 16384],
        ..CartData::default()
    };
    let mapper = create_mapper(&mut data).expect("QTAI registered");
    (
        Bus::new(Cartridge::new(data, mapper), None, Machine::Ntsc),
        font,
    )
}

fn qtai_latch(bus: &mut Bus, value: u8, ctx: &PpuBusCtx) {
    bus.cpu_write(0xda00, 1, 0); // Write QTAI RAM, vertical mirror.
    bus.cart.write_nt(0x21, value);
    bus.cpu_write(0xda00, 0, 0); // Reads still latch QTAI RAM.
    bus.cart.read_nt(0x21, ctx);
}

fn qtai_font_fetches(chr_size: usize) {
    let (mut bus, font) = qtai_bus(chr_size);
    let bg = PpuBusCtx {
        bg_fetch: true,
        render_enabled: true,
        ..PpuBusCtx::default()
    };
    let sprite = PpuBusCtx {
        sprite_fetch: true,
        render_enabled: true,
        ..PpuBusCtx::default()
    };
    let ordinary = PpuBusCtx::default();
    bus.cpu_write(0xd500, 0, 0);
    bus.cart.ppu_write(0x127, 0x29, &ordinary);
    bus.cart.ppu_write(0x1127, 0x96, &ordinary);
    for bank in [0u8, 1, 17, 63] {
        for plane_one in [false, true] {
            qtai_latch(
                &mut bus,
                0x40 | bank | if plane_one { 0x80 } else { 0 },
                &bg,
            );
            for address in [0u16, 1, 7, 0x10, 0x127, 0xff7, 0x1127] {
                let raw = (usize::from(bank) << 12) | usize::from(address & 0xfff);
                let physical = if chr_size == 128 * 1024 {
                    ((raw & 7) << 1) | ((raw & 0x10) >> 4) | ((raw & 0x3ffe0) >> 1)
                } else {
                    raw
                };
                assert_eq!(
                    bus.cart.ppu_read(address, &bg),
                    font[physical],
                    "font {chr_size}, bank {bank}, address {address:04X}"
                );
                assert_eq!(
                    bus.cart.ppu_read(address | 8, &bg),
                    if plane_one { 0xff } else { 0 }
                );
            }
            // Sprite/debug accesses always see ordinary banked CHR-RAM.
            assert_eq!(bus.cart.ppu_read(0x127, &sprite), 0x29);
            assert_eq!(bus.cart.ppu_read(0x127, &ordinary), 0x29);
            assert_eq!(bus.cart.ppu_read(0x1127, &sprite), 0x96);
        }
    }
    for (qt_bank, expected) in [(0, 0x29), (1, 0x96)] {
        qtai_latch(&mut bus, qt_bank, &bg); // Bit 6 clear: use QTAI-selected RAM.
        bus.cpu_write(0xd500, qt_bank ^ 1, 0);
        assert_eq!(bus.cart.ppu_read(0x127, &bg), expected);
    }
    bus.cpu_write(0xd500, 1, 0);
    qtai_latch(&mut bus, 0x40, &bg);
    assert_eq!(bus.cart.ppu_read(0x127, &sprite), 0x96);
    assert_eq!(bus.cart.ppu_read(0x127, &ordinary), 0x96);
}

#[test]
fn m547_qtai_background_128k_remapped_font_and_chr_ram_fallback() {
    qtai_font_fetches(128 * 1024);
}

#[test]
fn m547_qtai_background_256k_font_and_chr_ram_fallback() {
    qtai_font_fetches(256 * 1024);
}

#[test]
fn m547_qtai_nametable_ram_write_select_and_mirror_banks() {
    let (mut bus, _) = qtai_bus(256 * 1024);
    let ctx = PpuBusCtx {
        bg_fetch: true,
        ..PpuBusCtx::default()
    };
    for horizontal in [false, true] {
        let mode = if horizontal { 2 } else { 0 };
        let second = if horizontal { 0x800 } else { 0x400 };
        bus.cpu_write(0xda00, mode, 0);
        bus.cart.write_nt(0x21, 0x36);
        bus.cart.write_nt(second + 0x21, 0x49);
        bus.cpu_write(0xda00, mode | 1, 0);
        bus.cart.write_nt(0x21, 0x40);
        bus.cart.write_nt(second + 0x21, 0xc0);
        bus.cpu_write(0xda00, mode, 0);
        assert_eq!(bus.cart.read_nt(0x21, &ctx), 0x36);
        assert_eq!(bus.cart.ppu_read(8, &ctx), 0);
        // Attribute fetches must not replace the latched QTAI byte.
        bus.cart.read_nt(second + 0x3c0, &ctx);
        assert_eq!(bus.cart.ppu_read(8, &ctx), 0);
        assert_eq!(bus.cart.read_nt(second + 0x21, &ctx), 0x49);
        assert_eq!(bus.cart.ppu_read(8, &ctx), 0xff);
    }
}

const UNIF_ALIASES: [(&str, u16); 15] = [
    ("DRIPGAME", 284),
    ("KONAMI-QTAI", 547),
    ("820310-C", 321),
    ("K-3032", 340),
    ("M2C52A", 380),
    ("GOLDEN-16IN1-SPC001", 396),
    ("K-3010", 438),
    ("K-3071", 438),
    ("DG574B", 445),
    ("TL-8042", 453),
    ("GN-23", 458),
    ("K-3102", 458),
    ("971107-00G", 462),
    ("K-3011", 498),
    ("K-3011-25", 498),
];

#[test]
fn all_fifteen_unif_aliases_parse_and_instantiate_expected_mappers() {
    for (board, expected) in UNIF_ALIASES {
        for name in [
            board.to_string(),
            board.to_lowercase(),
            format!("UNL-{board}"),
        ] {
            let spec =
                format!(r#"{{"format":"unif","board":"{name}","prg_kb":1024,"chr_kb":128}}"#);
            let image = nes2_spec::synthesize_rom(&nes2_spec::parse_json(&spec).unwrap()).unwrap();
            let parsed = unif::parse(&image, "next-alias.unf")
                .unwrap_or_else(|error| panic!("{name}: {error}"));
            assert_eq!(parsed.board.mapper_number(), expected, "{name}");
            let mut data = parsed.into_cart_data();
            assert_eq!(data.mapper_number, expected, "{name}");
            create_mapper(&mut data).unwrap_or_else(|error| panic!("{name}: {error}"));
        }
    }
}
