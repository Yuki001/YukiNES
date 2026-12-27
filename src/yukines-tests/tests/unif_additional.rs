//! Verify both the resolved identity and the actual wiring behind each MAPR.
use yukines_core::rom::unif::{self, BoardKind};
use yukines_tests::nes2_spec::{load_batch, parse_json, run_case, synthesize_unif};

#[test]
fn transformer_only_scancode_reads_count_as_input_polls() {
    use yukines_core::{bus::Bus, machine::Machine, mappers::unif::transformer::Transformer, rom::CartData, Cartridge};
    let cart = Cartridge::new(CartData::default(), Box::new(Transformer::new()));
    let mut bus = Bus::new(cart, None, Machine::Ntsc);
    for addr in 0x5000..=0x5004 {
        bus.cpu_read(addr, 0);
        bus.ppu.scanline = 239;
        bus.ppu.dot = 340;
        bus.tick_ppu();
        assert_eq!(bus.input.last_frame_lagged(), matches!(addr, 0x5002 | 0x5003));
    }
}

#[test]
fn transformer_power_clears_scan_counter_scancode_and_pending_irq() {
    use yukines_core::{mappers::unif::transformer::Transformer, rom::CartData, Cartridge};
    let mut c = Cartridge::new(CartData::default(), Box::new(Transformer::new()));
    c.mapper.set_keyboard_key(0x35, true);
    for _ in 0..1999 {
        c.mapper.cpu_tick(&mut c.data, &Default::default());
    }
    assert!(c.irq_line());
    assert_eq!(
        c.mapper.peek_cpu_exp(&c.data, 0x5000, &Default::default()),
        5
    );
    c.power_on();
    assert!(!c.irq_line());
    assert_eq!(
        c.mapper.peek_cpu_exp(&c.data, 0x5000, &Default::default()),
        0
    );
    c.mapper.set_keyboard_key(0x41, true);
    for _ in 0..999 {
        c.mapper.cpu_tick(&mut c.data, &Default::default());
    }
    assert!(!c.irq_line());
    c.mapper.cpu_tick(&mut c.data, &Default::default());
    assert!(c.irq_line());
    assert_eq!(
        c.mapper.peek_cpu_exp(&c.data, 0x5001, &Default::default()),
        4
    );
}

#[test]
fn board_names_select_the_expected_mapper_and_wiring() {
    let names = [
        ("UNL-LH09", 42, 0),
        ("BMC-A60AS", 51, 1),
        ("BMC-BS-N032", 61, 1),
        ("UNL-FC-28-5027", 197, 1),
        ("BTL-150in1A", 235, 0),
        ("BMC-212-HONG-KONG", 235, 0),
        ("BMC-GKCXIN1", 288, 0),
        ("BMC-GF-401CD", 285, 1),
        ("BMC-820733C", 315, 0),
        ("BMC-820561C", 377, 0),
        ("BMC-830561C", 377, 0),
        ("BMC-JY88S", 411, 0),
        ("BMC-830768C", 448, 0),
        ("UNL-KS7009", 486, 0),
        ("BTL-MARIO1-MALEE2", 55, 0),
        ("UNL-SA-016-1M", 79, 0),
        ("BMC-8203", 583, 0),
        ("Yhc-SmallGame-Cart", 500, 3),
        ("Yhc-MMC1-Cart", 500, 4),
        ("Yhc-MMC3-Cart", 500, 5),
        ("Yhc-MMC5-Cart", 500, 6),
        ("Yhc-VRC-Hybrid-Cart", 500, 7),
    ];
    let batch = load_batch("extended/unif_additional.json").unwrap();
    assert_eq!(batch.names().len(), names.len());
    for (name, mapper, sub) in names {
        let key = name.to_ascii_lowercase().replace('-', "_");
        let case = batch.case(&format!("unif_{key}")).unwrap();
        for board in [name.to_string(), name.to_lowercase(), format!(" {name} ")] {
            check(&board, mapper, sub);
        }
        run_case(case).unwrap();
    }
}

#[test]
fn leading_space_before_prefix_is_padding() {
    check(" BMC-STREETFIGTER-GAME4IN1", 49, 1);
    check(" BMC-RESET-TXROM", 313, 0);
}

fn check(name: &str, mapper: u16, sub: u8) {
    let spec = parse_json(&format!(r#"{{"board":"{name}","prg_kb":32}}"#)).unwrap();
    let data = synthesize_unif(&spec).unwrap();
    let image = unif::parse(&data, "variant.unf").unwrap();
    assert_eq!(image.board.kind, BoardKind::Mapped(mapper, sub), "{name}");
}
